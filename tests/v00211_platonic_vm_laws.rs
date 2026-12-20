//! Platonic VM & MOP SplitMix64 counterfactual laws (`O_VM_MOP_ITER`).

use blindbrowser::reg_vm::RegVm;
use blindbrowser::zero_js_ast::{JsPolicy, JsTrap};

fn splitmix64(state: &mut u64) -> u64 {
    *state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

fn new_browser_vm() -> RegVm {
    let mut vm = RegVm::new(JsPolicy::browser_default());
    vm.install_web_apis();
    vm
}

#[test]
fn myp_extends_promise_default_and_explicit_ctor_counterfactual_law() {
    let mut rng = 0x51A7_0021_1000_0001u64;
    let x1 = (splitmix64(&mut rng) & 0x0FFF) as i64;
    let d1 = ((splitmix64(&mut rng) & 0x0FFF) | 1) as i64;
    let x2 = (splitmix64(&mut rng) & 0x0FFF) as i64;
    let d2 = ((splitmix64(&mut rng) & 0x0FFF) | 1) as i64;
    assert_ne!((x1, d1), (x2, d2));

    let eval_pair = |x: i64, d: i64| -> String {
        let mut vm = new_browser_vm();
        let src = format!(
            r#"
            class MyP extends Promise {{}}
            class ExplicitP extends Promise {{
                constructor(f) {{
                    super(f);
                }}
            }}
            globalThis.__out = null;
            const p0 = MyP.resolve({x});
            const p1 = p0.then(v => v + {d});
            p1.then(v => {{ globalThis.__out = v; }});
            const ep = ExplicitP.resolve({x}).then(v => v + {d} * 2);
            JSON.stringify([
                Object.getPrototypeOf(MyP) === Promise,
                Promise[Symbol.species] === Promise,
                MyP[Symbol.species] === MyP,
                p0 instanceof MyP,
                p1 instanceof MyP,
                ep instanceof ExplicitP,
                ep instanceof MyP
            ]);
            "#
        );
        let head = vm.eval_ts(&src).expect("MyP extends Promise eval");
        let flags = vm.format_word(head);
        let resolved = vm
            .eval_ts("globalThis.__out")
            .expect("read resolved value");
        let val = vm.format_word(resolved);
        format!("{flags}|{val}")
    };

    let r1 = eval_pair(x1, d1);
    let r2 = eval_pair(x2, d2);
    assert_eq!(
        r1,
        format!("[true,true,true,true,true,true,false]|{}", x1 + d1)
    );
    assert_eq!(
        r2,
        format!("[true,true,true,true,true,true,false]|{}", x2 + d2)
    );
    assert_ne!(r1, r2);
}

#[test]
fn object_groupby_null_proto_counterfactual_law() {
    let mut rng = 0x51A7_0021_1000_0002u64;
    let a = (splitmix64(&mut rng) & 0xFF) as i64;
    let b = ((splitmix64(&mut rng) & 0xFF) ^ 0x55) as i64;
    assert_ne!(a, b);

    let run = |base: i64| -> String {
        let mut vm = new_browser_vm();
        let src = format!(
            r#"
            const items = [{base}, {base} + 1, {base} + 2, {base} + 3];
            const g = Object.groupBy(items, x => (x % 2 === 0 ? "even" : "odd"));
            JSON.stringify([
                Object.getPrototypeOf(g) === null,
                !("toString" in g),
                g.even,
                g.odd
            ]);
            "#
        );
        let res = vm.eval_ts(&src).expect("Object.groupBy eval");
        vm.format_word(res)
    };

    let o1 = run(a);
    let o2 = run(b);
    assert!(o1.starts_with("[true,true,"), "got {o1}");
    assert!(o2.starts_with("[true,true,"), "got {o2}");
    assert_ne!(o1, o2);
}

#[test]
fn iterator_from_helpers_counterfactual_law() {
    let mut rng = 0x51A7_0021_1000_0003u64;
    let m1 = ((splitmix64(&mut rng) & 0x1F) + 2) as i64;
    let m2 = ((splitmix64(&mut rng) & 0x1F) + 35) as i64;
    assert_ne!(m1, m2);

    let run = |mult: i64| -> String {
        let mut vm = new_browser_vm();
        let src = format!(
            r#"
            const out = Iterator.from([1, 2, 3, 4, 5, 6])
                .filter(x => x % 2 === 0)
                .map(x => x * {mult})
                .take(2)
                .toArray();
            JSON.stringify(out);
            "#
        );
        let res = vm.eval_ts(&src).expect("Iterator.from eval");
        vm.format_word(res)
    };

    let r1 = run(m1);
    let r2 = run(m2);
    assert_eq!(r1, format!("[{},{}]", 2 * m1, 4 * m1));
    assert_eq!(r2, format!("[{},{}]", 2 * m2, 4 * m2));
    assert_ne!(r1, r2);
}

#[test]
fn primordial_core_lockout_counterfactual_law() {
    let mut rng = 0x51A7_0021_1000_0004u64;
    let k1 = format!("pwn_{}", splitmix64(&mut rng) & 0xFFFF);
    let k2 = format!("pwn_{}", splitmix64(&mut rng) & 0xFFFF);
    assert_ne!(k1, k2);

    for k in [k1, k2] {
        for target in ["Object.prototype", "Array.prototype", "Promise.prototype"] {
            let mut vm = new_browser_vm();
            let src = format!("{target}.{k} = 1;");
            assert_eq!(
                vm.eval_ts(&src),
                Err(JsTrap::PrototypePollutionBlocked),
                "{target}.{k} must remain locked"
            );
        }
    }
}

#[test]
fn typedarray_ownkeys_and_webidl_static_and_arity_law() {
    let mut rng = 0x51A7_0021_1000_0005u64;
    let v1 = (splitmix64(&mut rng) & 0x7F) as u8;
    let v2 = ((splitmix64(&mut rng) & 0x7F) as u8) ^ 0x41;
    assert_ne!(v1, v2);

    let mut vm = new_browser_vm();
    let src = format!(
        r#"
        const u = new Uint8Array([{v1}, {v2}]);
        const sym = Symbol("k_{v1}");
        const rec = {{ b_{v2}: {v2}, a_{v1}: {v1}, [sym]: 1 }};
        const keys = Reflect.ownKeys(rec);
        const hasAbort = Object.hasOwn(AbortSignal, "abort");
        const descAbort = Object.getOwnPropertyDescriptor(AbortSignal, "abort");
        let docArityErr = false;
        try {{
            Document.prototype.createElement.call(document);
        }} catch (e) {{
            docArityErr = e instanceof TypeError;
        }}
        let nodeArityErr = false;
        try {{
            const div = document.createElement("div");
            const span = document.createElement("span");
            Node.prototype.insertBefore.call(div, span);
        }} catch (e) {{
            nodeArityErr = e instanceof TypeError;
        }}
        JSON.stringify([
            keys.length === 3 && keys[2] === sym,
            u[0] === {v1} && u[1] === {v2},
            hasAbort,
            typeof descAbort?.value === "function" && descAbort.enumerable && descAbort.configurable,
            docArityErr,
            nodeArityErr
        ]);
        "#
    );
    let res = vm.eval_ts(&src).expect("typedarray + webidl mop law");
    assert_eq!(vm.format_word(res), "[true,true,true,true,true,true]");
}

#[test]
fn locale_compare_uca_collation_and_collator_parity_counterfactual_law() {
    let mut rng = 0x51A7_0021_1000_0006u64;
    let n1 = (splitmix64(&mut rng) % 90 + 10) as u32;
    let n2 = (splitmix64(&mut rng) % 90 + 100) as u32;
    assert_ne!(n1, n2);

    let eval_pair = |lo: u32, hi: u32| -> String {
        let mut vm = new_browser_vm();
        let src = format!(
            r#"
            const colDef = new Intl.Collator();
            const colNum = new Intl.Collator("en", {{ numeric: true, sensitivity: "base" }});
            const a = "item_{lo}";
            const b = "ITEM_{lo}";
            const numA = "v{lo}";
            const numB = "v{hi}";
            JSON.stringify([
                "Scroll".localeCompare("SVG"),
                "a".localeCompare("A"),
                "A".localeCompare("a"),
                "b".localeCompare("A"),
                "Z".localeCompare("a"),
                "same".localeCompare("same"),
                a.localeCompare(b),
                a.localeCompare(b) === colDef.compare(a, b),
                a.localeCompare(b, "en", {{ sensitivity: "base" }}),
                numA.localeCompare(numB, "en", {{ numeric: true, sensitivity: "base" }}),
                numA.localeCompare(numB, "en", {{ numeric: true, sensitivity: "base" }}) === colNum.compare(numA, numB)
            ]);
            "#
        );
        let res = vm.eval_ts(&src).expect("localeCompare eval");
        vm.format_word(res)
    };

    let r1 = eval_pair(n1, n2);
    let r2 = eval_pair(n2, n1);
    assert_eq!(r1, "[-1,-1,1,1,1,0,-1,true,0,-1,true]");
    assert_eq!(r2, "[-1,-1,1,1,1,0,-1,true,0,1,true]");
    assert_ne!(r1, r2);
}

#[test]
fn response_body_spec_null_and_stream_counterfactual_law() {
    let mut rng = 0x51A7_0021_1000_0007u64;
    let p1 = format!("pay_{:x}", splitmix64(&mut rng) & 0xFFFF_FFFF);
    let p2 = format!("pay_{:x}", splitmix64(&mut rng) & 0xFFFF_FFFF);
    assert_ne!(p1, p2);

    let run = |payload: &str| -> String {
        let mut vm = new_browser_vm();
        let src = format!(
            r#"
            globalThis.__respOut = null;
            const r302 = new Response(null, {{ status: 302, headers: {{ Location: "/next" }} }});
            const r = new Response(JSON.stringify({{ msg: "{payload}" }}));
            const rRaw = new Response("{payload}");
            const reader = rRaw.body.getReader();
            Promise.all([
                reader.read(),
                reader.read(),
                r.json(),
                r.clone().text(),
                rRaw.bytes(),
                rRaw.arrayBuffer()
            ]).then(([c1, c2, j, clonedTxt, u8, ab]) => {{
                const dec = Array.from(c1.value).map(b => String.fromCharCode(b)).join("");
                globalThis.__respOut = JSON.stringify([
                    r302.body === null,
                    typeof r302.body === "object",
                    "body" in r302,
                    r302.clone().body === null,
                    typeof r.body === "object" && r.body !== null,
                    r.body instanceof ReadableStream,
                    c1.done === false && dec === "{payload}",
                    c2.done === true,
                    j.msg,
                    JSON.parse(clonedTxt).msg,
                    u8.length === "{payload}".length,
                    ab.byteLength === "{payload}".length
                ]);
            }});
            "#
        );
        vm.eval_ts(&src).expect("Response.body eval");
        let out = vm.eval_ts("globalThis.__respOut").expect("read __respOut");
        vm.format_word(out)
    };

    let o1 = run(&p1);
    let o2 = run(&p2);
    assert_eq!(
        o1,
        format!("[true,true,true,true,true,true,true,true,\"{p1}\",\"{p1}\",true,true]")
    );
    assert_eq!(
        o2,
        format!("[true,true,true,true,true,true,true,true,\"{p2}\",\"{p2}\",true,true]")
    );
    assert_ne!(o1, o2);
}

#[test]
fn json_parse_reviver_ecma262_counterfactual_law() {
    let mut rng = 0x51A7_0021_1000_0008u64;
    let a1 = ((splitmix64(&mut rng) & 0x3F) + 10) as i64;
    let a2 = ((splitmix64(&mut rng) & 0x3F) + 80) as i64;
    let id1 = ((splitmix64(&mut rng) & 0x1F) + 10) as i64;
    let id2 = ((splitmix64(&mut rng) & 0x1F) + 50) as i64;
    assert_ne!((a1, id1), (a2, id2));

    let run = |val: i64, fid: i64| -> String {
        let mut vm = new_browser_vm();
        let src = format!(
            r#"
            const seen = [];
            const holderOk = [];
            const flight = JSON.parse(
                '{{"row":["$","span",null,{{"ref":"${fid}","drop":1,"n":{val}}}],"arr":[1,2,3]}}',
                function(k, v) {{
                    seen.push(k);
                    holderOk.push(this[k] === v);
                    if (k === "drop" || k === "1") return undefined;
                    if (typeof v === "string" && v.startsWith("$") && v.length > 1) {{
                        return {{ id: Number(v.slice(1)), resolved: true }};
                    }}
                    return typeof v === "number" ? v + 1 : v;
                }}
            );
            const ignored = JSON.parse('{{"v":{val}}}', null);
            const protoSafe = JSON.parse(
                '{{"__proto__":{{"polluted":{val}}},"ok":1}}',
                (k, v) => (k === "__proto__" ? {{ polluted: {fid} }} : v)
            );
            const desc = Object.getOwnPropertyDescriptor(protoSafe, "__proto__");
            JSON.stringify([
                seen.join(","),
                holderOk.every(Boolean),
                "drop" in flight.row[3],
                flight.row[3].ref.id,
                flight.row[3].ref.resolved,
                flight.row[3].n,
                flight.arr.length,
                flight.arr[0],
                1 in flight.arr,
                flight.arr[2],
                ignored.v,
                !!desc,
                desc ? desc.value.polluted : 0,
                ({{}}).polluted === undefined
            ]);
            "#
        );
        let res = vm.eval_ts(&src).expect("JSON.parse reviver eval");
        vm.format_word(res)
    };

    let r1 = run(a1, id1);
    let r2 = run(a2, id2);
    assert!(r1.contains("true,false,"), "expected holderOk=true and drop deleted: {r1}");
    assert!(r2.contains("true,false,"), "expected holderOk=true and drop deleted: {r2}");
    assert_eq!(
        r1,
        format!(
            "[\"0,1,2,ref,drop,n,3,row,0,1,2,arr,\",true,false,{id1},true,{},3,2,false,4,{a1},true,{id1},true]",
            a1 + 1
        )
    );
    assert_eq!(
        r2,
        format!(
            "[\"0,1,2,ref,drop,n,3,row,0,1,2,arr,\",true,false,{id2},true,{},3,2,false,4,{a2},true,{id2},true]",
            a2 + 1
        )
    );
    assert_ne!(r1, r2);

    // Depth guard (> 128) must fail cleanly instead of overflowing the stack.
    let mut vm = new_browser_vm();
    let open = "[".repeat(140);
    let close = "]".repeat(140);
    let deep_src = format!("JSON.parse('{open}1{close}', (k, v) => v);");
    let deep_res = vm.eval_ts(&deep_src);
    assert!(
        matches!(deep_res, Err(JsTrap::RuntimeError(_))),
        "expected bounded depth error, got {deep_res:?}"
    );
}

#[test]
fn typed_array_from_of_counterfactual_law() {
    let mut rng = 0x51A7_0021_1000_0009u64;
    let a1 = ((splitmix64(&mut rng) & 0x3F) + 5) as i64;
    let a2 = ((splitmix64(&mut rng) & 0x3F) + 80) as i64;
    let b1 = ((splitmix64(&mut rng) & 0x1F) + 1) as i64;
    let b2 = ((splitmix64(&mut rng) & 0x1F) + 40) as i64;
    assert_ne!((a1, b1), (a2, b2));

    let run = |a: i64, b: i64| -> String {
        let mut vm = new_browser_vm();
        let src = format!(
            r#"
            const empty = Uint8Array.from([]);
            const u8 = new Uint8Array([{a}, {b}]);
            const u8Copy = Uint8Array.from(u8);
            const ctx = {{ bias: {b} }};
            const u8Set = Uint8Array.from(new Set([{a}, {a} + 1]), function(x, i) {{
                return x + i + this.bias;
            }}, ctx);
            const u8Like = Uint8Array.from({{ length: 2, 0: {a}, 1: {b} }});
            const u8Str = Uint8Array.from("123", Number);
            const u8Of = Uint8Array.of(257, {a});
            const i8Of = Int8Array.of(255, -1, {a});
            const u8cOf = Uint8ClampedArray.of(-5, 300, 1.5, 2.5);
            const f64From = Float64Array.from([1.5, 2.5], x => x * 2);
            const i16Call = Int16Array.from.call(Int16Array, [32768, {a}]);
            const u16Of = Uint16Array.of(-1, {a});
            const i32From = Int32Array.from([{a}, -7]);
            const u32Of = Uint32Array.of(-1, {a});
            const f32Of = Float32Array.of(1.5, -2.5);
            const u8Call = Uint8Array.from.call(Uint8Array, [{a}, 256]);
            const bi64From = BigInt64Array.from([1, 2], x => BigInt(x + {a}));
            const bu64Of = BigUint64Array.of(BigInt({a}), BigInt({b}));
            let badMap = "ok";
            try {{
                Int32Array.from([1, 2], 123);
            }} catch (e) {{
                badMap = e.name;
            }}
            let badNull = "ok";
            try {{
                Uint8Array.from(null);
            }} catch (e) {{
                badNull = e.name;
            }}
            let hostileLen = "ok";
            try {{
                Uint8Array.from({{ length: 1e12 }});
            }} catch (e) {{
                hostileLen = e.name;
            }}
            JSON.stringify([
                typeof Uint8Array.from,
                typeof Uint8Array.of,
                typeof Int8Array.from,
                typeof Float64Array.of,
                empty.length,
                typeof empty.toHex,
                u8Copy.join(","),
                u8Set.join(","),
                u8Like.join(","),
                u8Str.join(","),
                u8Of.join(","),
                i8Of.join(","),
                u8cOf.join(","),
                f64From.join(","),
                i16Call.join(","),
                u16Of.join(","),
                i32From.join(","),
                u32Of.join(","),
                f32Of.join(","),
                u8Call.join(","),
                bi64From.join(","),
                bu64Of.join(","),
                badMap,
                badNull,
                hostileLen,
                u8Copy instanceof Uint8Array,
                i8Of instanceof Int8Array,
                u8cOf instanceof Uint8ClampedArray,
                f64From instanceof Float64Array
            ]);
            "#
        );
        let res = vm.eval_ts(&src).expect("TypedArray.from/of eval");
        vm.format_word(res)
    };

    let r1 = run(a1, b1);
    let r2 = run(a2, b2);
    let expected = |a: i64, b: i64| {
        format!(
            "[\"function\",\"function\",\"function\",\"function\",0,\"undefined\",\"{a},{b}\",\"{},{}\",\"{a},{b}\",\"1,2,3\",\"1,{a}\",\"-1,-1,{}\",\"0,255,2,2\",\"3,5\",\"-32768,{a}\",\"65535,{a}\",\"{a},-7\",\"4294967295,{a}\",\"1.5,-2.5\",\"{a},0\",\"{},{}\",\"{a},{b}\",\"TypeError\",\"TypeError\",\"RangeError\",true,true,true,true]",
            a + b,
            a + 1 + 1 + b,
            a as i8,
            1 + a,
            2 + a
        )
    };
    assert_eq!(r1, expected(a1, b1));
    assert_eq!(r2, expected(a2, b2));
    assert_ne!(r1, r2);
}

fn verify_arr_custom_proto_and_wx(seed: u64) -> (bool, bool, bool, bool) {
    let mut rng = seed;
    let s = ((splitmix64(&mut rng) & 0x0FFF) | 1) as i64;
    let tag = ((splitmix64(&mut rng) & 0x0FFF) + 17) as i64;
    let mut vm = new_browser_vm();
    let src = format!(
        r#"
        const p = Object.create(Array.prototype);
        let log = 0;
        p.customProp = {tag};
        p.customMethod = function(d) {{ return this.length + d; }};
        p.push = function(...a) {{
            log += a[0];
            return Array.prototype.push.apply(this, a);
        }};
        const arr = [];
        arr.__proto__ = p;
        const pushedLen = arr.push({s});
        const protoEq = Object.getPrototypeOf(arr) === p && arr.__proto__ === p;
        const propOk = arr.customProp === {tag} && arr.customMethod(5) === 6;
        const instBefore = (arr instanceof Array) && (arr instanceof Object);
        const isArrBefore = Array.isArray(arr);
        const mapped = arr.map(x => x + 1);
        Object.setPrototypeOf(arr, null);
        const nullProtoEq = Object.getPrototypeOf(arr) === null;
        const instAfterNull = !(arr instanceof Array) && !(arr instanceof Object);
        const isArrAfterNull = Array.isArray(arr);
        const pushUndefAfterNull = typeof arr.push === "undefined";
        const arr2 = [];
        Object.setPrototypeOf(arr2, {{ k: {tag} }});
        const plainProtoOk = arr2.k === {tag} && !(arr2 instanceof Array) && (arr2 instanceof Object) && Array.isArray(arr2);
        let pushNullBlocked = false;
        try {{ arr.push(1); }} catch (e) {{ pushNullBlocked = true; }}
        JSON.stringify([
            protoEq && nullProtoEq,
            log === {s} && pushedLen === 1 && arr[0] === {s} && mapped[0] === {s} + 1 && propOk && pushNullBlocked,
            instBefore && isArrBefore && instAfterNull && isArrAfterNull && pushUndefAfterNull && plainProtoOk,
            log,
            arr.customProp === undefined
        ]);
        "#
    );
    let res = vm.eval_ts(&src).expect("arr custom proto eval");
    let out = vm.format_word(res);
    let parsed: Vec<String> = out
        .trim_matches(|c| c == '[' || c == ']')
        .split(',')
        .map(|x| x.to_string())
        .collect();
    assert_eq!(parsed.len(), 5, "unexpected output {out}");
    assert_eq!(parsed[3], s.to_string());
    assert_eq!(parsed[4], "true");

    let mut blocked = true;
    for bad in [
        "Array.prototype.pwn = 1;",
        "Object.setPrototypeOf(Array.prototype, {});",
        "const a = []; a.__proto__ = window;",
        "const b = []; b.__proto__ = new Proxy({}, {});",
        "const c = []; Object.setPrototypeOf(c, window);",
        "const d = []; Object.freeze(d); d.__proto__ = Object.create(Array.prototype);",
        "const e = []; Object.preventExtensions(e); Object.setPrototypeOf(e, null);",
    ] {
        let mut bad_vm = new_browser_vm();
        if bad_vm.eval_ts(bad) != Err(JsTrap::PrototypePollutionBlocked) {
            blocked = false;
        }
    }
    (
        parsed[0] == "true",
        parsed[1] == "true",
        parsed[2] == "true",
        blocked,
    )
}

#[test]
fn arr_user_mutable_set_prototype_of_vue2_and_wx_lock_counterfactual_law() {
    let mut rng = 0x51A7_0021_1000_0099u64;
    let s1 = splitmix64(&mut rng);
    let s2 = splitmix64(&mut rng);
    assert_ne!(s1, s2);
    assert_eq!(verify_arr_custom_proto_and_wx(s1), (true, true, true, true));
    assert_eq!(verify_arr_custom_proto_and_wx(s2), (true, true, true, true));
}

fn verify_generic_push_and_intl_collator_and_wx(seed: u64) -> (f64, i32, bool) {
    let base_len: u64 = 4_294_967_296 + (seed & 0xFFFF);
    let val = (seed >> 16) & 0x7FFF_FFFF;
    let src = format!(
        r#"
        const obj = {{ length: {base_len} }};
        const ret = [].push.call(obj, {val});
        const cmp = new Intl.Collator(0, {{ numeric: 1 }}).compare("10", "2");
        if (ret !== obj.length || obj[{base_len}] !== {val}) {{
            throw new Error("push mismatch");
        }}
        [ret, cmp];
        "#
    );
    let mut vm = new_browser_vm();
    let res = vm.eval_ts(&src).expect("generic push and intl collator eval");
    let out = vm.format_word(res);
    let parts: Vec<&str> = out.trim_matches(|c| c == '[' || c == ']').split(',').collect();
    assert_eq!(parts.len(), 2, "unexpected output: {out}");
    let ret_len: f64 = parts[0].trim().parse().expect("ret_len parse");
    let cmp_val: i32 = parts[1].trim().parse().expect("cmp_val parse");

    let mut blocked = true;
    for bad in [
        format!("Array.prototype.push = function() {{ return {val}; }};"),
        format!("[].push.call(Array.prototype, {val});"),
        "Object.setPrototypeOf(Array.prototype, {});".to_string(),
        format!("Object.prototype.pwn_{val} = {val};"),
    ] {
        let mut bad_vm = new_browser_vm();
        if bad_vm.eval_ts(&bad) != Err(JsTrap::PrototypePollutionBlocked) {
            blocked = false;
        }
    }
    (ret_len, cmp_val, blocked)
}

#[test]
fn chartjs_corejs_generic_array_push_intl_collator_counterfactual_law() {
    let mut rng = 0xC4A7_105E_2026_0010u64;
    let s1 = splitmix64(&mut rng);
    let s2 = splitmix64(&mut rng);
    assert_ne!(s1 & 0xFFFF, s2 & 0xFFFF);
    let r1 = verify_generic_push_and_intl_collator_and_wx(s1);
    let r2 = verify_generic_push_and_intl_collator_and_wx(s2);
    assert_eq!(r1.0, (4_294_967_296 + (s1 & 0xFFFF) + 1) as f64);
    assert_eq!(r2.0, (4_294_967_296 + (s2 & 0xFFFF) + 1) as f64);
    assert_ne!(r1.0, r2.0);
    assert_eq!(r1.1, 1);
    assert_eq!(r2.1, 1);
    assert!(r1.2 && r2.2);
}

fn verify_arguments_exotic_and_callee(seed: u64) -> (i64, i64, bool) {
    let mut rng = seed;
    let s1 = ((splitmix64(&mut rng) & 0x0FFF) + 11) as i64;
    let s2 = ((splitmix64(&mut rng) & 0x0FFF) + 4129) as i64;
    let a = ((splitmix64(&mut rng) & 0x0FF) + 3) as i64;
    let b = ((splitmix64(&mut rng) & 0x0FF) + 17) as i64;
    let mut vm = new_browser_vm();
    let src = format!(
        r#"
        function CONSTRUCTOR(tag) {{
            const fn = function() {{
                return arguments.callee.Init.call(this, arguments);
            }};
            fn.Init = function(args) {{
                return tag + args[0] * 3 + args[1];
            }};
            return fn;
        }}
        const C1 = CONSTRUCTOR({s1});
        const C2 = CONSTRUCTOR({s2});
        const r1 = C1({a}, {b});
        const r2 = C2({a}, {b});

        function add3(x, y, z) {{ return this.base + x + y + z; }}
        function viaApply() {{ return add3.apply({{ base: 10 }}, arguments); }}
        function viaReflect() {{ return Reflect.apply(add3, {{ base: 20 }}, arguments); }}
        const applyOk = viaApply({a}, {b}, 5) === (10 + {a} + {b} + 5)
            && viaReflect({a}, {b}, 7) === (20 + {a} + {b} + 7)
            && add3.apply({{ base: 1 }}, {{ length: 3, 0: {a}, 1: {b}, 2: 2 }}) === (1 + {a} + {b} + 2);

        function inspectArgs(x, y) {{
            const spread = [...arguments];
            const forOf = [];
            for (const v of arguments) forOf.push(v);
            const keys = Object.keys(arguments);
            return !Array.isArray(arguments)
                && Object.prototype.toString.call(arguments) === "[object Arguments]"
                && arguments.length === 2
                && spread.length === 2 && spread[0] === x && spread[1] === y
                && forOf.length === 2 && forOf[0] === x && forOf[1] === y
                && keys.length === 2 && keys[0] === "0" && keys[1] === "1"
                && !Object.prototype.propertyIsEnumerable.call(arguments, "length")
                && !Object.prototype.propertyIsEnumerable.call(arguments, "callee");
        }}
        const exoticOk = inspectArgs({a}, {b});

        function strictCheck() {{
            "use strict";
            let getThrew = false;
            let setThrew = false;
            try {{ void arguments.callee; }} catch (e) {{ getThrew = e instanceof TypeError; }}
            try {{ arguments.callee = 123; }} catch (e) {{ setThrew = e instanceof TypeError; }}
            const desc = Object.getOwnPropertyDescriptor(arguments, "callee");
            return getThrew && setThrew && desc && desc.enumerable === false && desc.configurable === false;
        }}
        const strictOk = strictCheck({a});

        let hostileBlocked = false;
        try {{ add3.apply(null, {{ length: 1048577 }}); }} catch (e) {{ hostileBlocked = e instanceof RangeError; }}

        function takeRest(head, ...tail) {{
            return head === {a} && Array.isArray(tail) && tail.length === 2 && tail[0] === {b} && tail[1] === 99;
        }}
        const restOk = takeRest({a}, {b}, 99);

        JSON.stringify([r1, r2, applyOk, exoticOk, strictOk, hostileBlocked && restOk]);
        "#
    );
    let res = vm.eval_ts(&src).expect("arguments exotic eval");
    let out = vm.format_word(res);
    let parts: Vec<&str> = out.trim_matches(|c| c == '[' || c == ']').split(',').collect();
    assert_eq!(parts.len(), 6, "unexpected output: {out}");
    let r1: i64 = parts[0].trim().parse().expect("r1");
    let r2: i64 = parts[1].trim().parse().expect("r2");
    assert_eq!(r1, s1 + a * 3 + b);
    assert_eq!(r2, s2 + a * 3 + b);
    assert_eq!(&parts[2..6], &["true", "true", "true", "true"], "subchecks failed: {out}");
    (r1, r2, true)
}

#[test]
fn arguments_exotic_callee_and_apply_counterfactual_law() {
    let mut rng = 0xA965_0021_1000_00C1u64;
    let seed1 = splitmix64(&mut rng);
    let seed2 = splitmix64(&mut rng);
    let (r1a, r2a, ok_a) = verify_arguments_exotic_and_callee(seed1);
    let (r1b, r2b, ok_b) = verify_arguments_exotic_and_callee(seed2);
    assert_ne!(r1a, r2a);
    assert_ne!(r1a, r1b);
    assert_ne!(r2a, r2b);
    assert!(ok_a && ok_b);
}
