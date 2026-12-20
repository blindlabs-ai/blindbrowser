//! ECMA-2024 Primitive Wrapper, `ToObject`, Brand-Check & `StringCreate` Laws (`H11` Lane 1).

use blindbrowser::reg_vm::RegVm;
use blindbrowser::zero_js_ast::JsPolicy;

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

fn rand_ident(rng: &mut u64, prefix: &str) -> String {
    let v = splitmix64(rng);
    format!("{prefix}_{:x}", v & 0xFFFF_FFFF)
}

#[test]
fn new_string_vs_call_string_and_exotic_utf16_counterfactual_law() {
    let mut rng = 0x11_0001_5EED_0001u64;
    let s1 = format!("{}.{}", rand_ident(&mut rng, "Br"), rand_ident(&mut rng, "Sub"));
    let s2 = format!("{}.{}", rand_ident(&mut rng, "Alt"), rand_ident(&mut rng, "Tag"));
    assert_ne!(s1, s2);

    let run = |s: &str| -> String {
        let mut vm = new_browser_vm();
        let src = format!(
            r#"
            const prim = String("{s}");
            const wrap = new String("{s}");
            wrap[0] = "Z";
            wrap.length = 999;
            const d0 = Object.getOwnPropertyDescriptor(wrap, "0");
            const dlen = Object.getOwnPropertyDescriptor(wrap, "length");
            const astral = new String("\u{{1F600}}");
            let symNewErr = false;
            try {{ new String(Symbol("sym")); }} catch (e) {{ symNewErr = e instanceof TypeError; }}
            const symCall = String(Symbol("sym"));
            JSON.stringify([
                typeof prim,
                typeof wrap,
                wrap instanceof String,
                Object.getPrototypeOf(wrap) === String.prototype,
                wrap.length,
                wrap[0],
                wrap.valueOf(),
                wrap.toString(),
                Object.keys(wrap).length,
                Object.keys(wrap)[0],
                d0.writable,
                d0.enumerable,
                d0.configurable,
                dlen.value,
                dlen.writable,
                dlen.enumerable,
                dlen.configurable,
                astral.length,
                Object.keys(astral),
                symNewErr,
                symCall
            ]);
            "#
        );
        let res = vm.eval_ts(&src).expect("new String counterfactual law");
        vm.format_word(res)
    };

    let r1 = run(&s1);
    let r2 = run(&s2);
    let len1 = s1.encode_utf16().count();
    let len2 = s2.encode_utf16().count();
    let ch1 = s1.chars().next().expect("non-empty s1");
    let ch2 = s2.chars().next().expect("non-empty s2");
    assert_eq!(
        r1,
        format!(
            "[\"string\",\"object\",true,true,{len1},\"{ch1}\",\"{s1}\",\"{s1}\",{len1},\"0\",false,true,false,{len1},false,false,false,2,[\"0\",\"1\"],true,\"Symbol(sym)\"]"
        )
    );
    assert_eq!(
        r2,
        format!(
            "[\"string\",\"object\",true,true,{len2},\"{ch2}\",\"{s2}\",\"{s2}\",{len2},\"0\",false,true,false,{len2},false,false,false,2,[\"0\",\"1\"],true,\"Symbol(sym)\"]"
        )
    );
    assert_ne!(r1, r2);
}

#[test]
fn new_number_and_boolean_wrapper_counterfactual_laws() {
    let mut rng = 0x11_0001_5EED_0002u64;
    let n1 = ((splitmix64(&mut rng) & 0x0FFF) | 10) as i64;
    let n2 = ((splitmix64(&mut rng) & 0x0FFF) | 10) as i64 + 17;
    assert_ne!(n1, n2);

    let run = |n: i64, b: bool| -> String {
        let mut vm = new_browser_vm();
        let b_str = if b { "true" } else { "false" };
        let src = format!(
            r#"
            const pn = Number({n});
            const wn = new Number({n});
            const wnSym = new Number({{ [Symbol.toPrimitive]() {{ return {n} + 1; }} }});
            const wnVal = new Number({{ valueOf() {{ return {n} + 2; }} }});
            let symNumErr = false;
            try {{ new Number(Symbol("x")); }} catch (e) {{ symNumErr = e instanceof TypeError; }}
            let bigNumErr = false;
            try {{ new Number(1n); }} catch (e) {{ bigNumErr = e instanceof TypeError; }}
            const bigCall = Number(1n);

            const pb = Boolean({b_str});
            const wb = new Boolean({b_str});
            const wbFromObj = new Boolean(new Boolean(false));
            JSON.stringify([
                typeof pn,
                typeof wn,
                wn instanceof Number,
                Object.getPrototypeOf(wn) === Number.prototype,
                Object.keys(wn),
                wn.valueOf(),
                wn.toFixed(2),
                wn.toString(16),
                wnSym.valueOf(),
                wnVal.valueOf(),
                symNumErr,
                bigNumErr,
                bigCall,
                typeof pb,
                typeof wb,
                wb instanceof Boolean,
                Object.getPrototypeOf(wb) === Boolean.prototype,
                Object.keys(wb),
                wb.valueOf(),
                wb.toString(),
                wbFromObj.valueOf()
            ]);
            "#
        );
        let res = vm.eval_ts(&src).expect("new Number/Boolean counterfactual law");
        vm.format_word(res)
    };

    let r1 = run(n1, true);
    let r2 = run(n2, false);
    assert_eq!(
        r1,
        format!(
            "[\"number\",\"object\",true,true,[],{n1},\"{n1}.00\",\"{:x}\",{},{},true,true,1,\"boolean\",\"object\",true,true,[],true,\"true\",true]",
            n1,
            n1 + 1,
            n1 + 2
        )
    );
    assert_eq!(
        r2,
        format!(
            "[\"number\",\"object\",true,true,[],{n2},\"{n2}.00\",\"{:x}\",{},{},true,true,1,\"boolean\",\"object\",true,true,[],false,\"false\",true]",
            n2,
            n2 + 1,
            n2 + 2
        )
    );
    assert_ne!(r1, r2);
}

#[test]
fn to_object_word_prim_wrappers_counterfactual_law() {
    let mut rng = 0x11_0001_5EED_0003u64;
    let s1 = rand_ident(&mut rng, "ObjS");
    let s2 = rand_ident(&mut rng, "ObjT");
    let n1 = ((splitmix64(&mut rng) & 0x3FF) | 5) as i64;
    let n2 = ((splitmix64(&mut rng) & 0x3FF) | 5) as i64 + 9;
    assert_ne!((&s1, n1), (&s2, n2));

    let run = |s: &str, n: i64| -> String {
        let mut vm = new_browser_vm();
        let src = format!(
            r#"
            const os = Object("{s}");
            const on = Object({n});
            const ob = Object(true);
            const osym = Object(Symbol("k"));
            const onull = Object(null);
            const oundef = Object(undefined);
            JSON.stringify([
                typeof os,
                os instanceof String,
                Object.keys(os).length,
                os.length,
                os.valueOf(),
                os.toUpperCase(),
                typeof on,
                on instanceof Number,
                Object.keys(on),
                on.valueOf(),
                on.toFixed(1),
                typeof ob,
                ob instanceof Boolean,
                Object.keys(ob),
                ob.valueOf(),
                typeof osym,
                osym instanceof Symbol,
                Object.keys(osym),
                Object.prototype.toString.call(osym),
                Object.keys(onull),
                Object.getPrototypeOf(onull) === Object.prototype,
                Object.keys(oundef)
            ]);
            "#
        );
        let res = vm.eval_ts(&src).expect("Object(prim) counterfactual law");
        vm.format_word(res)
    };

    let r1 = run(&s1, n1);
    let r2 = run(&s2, n2);
    let u1 = s1.to_uppercase();
    let u2 = s2.to_uppercase();
    assert_eq!(
        r1,
        format!(
            "[\"object\",true,{},{},\"{s1}\",\"{u1}\",\"object\",true,[],{n1},\"{n1}.0\",\"object\",true,[],true,\"object\",true,[],\"[object Symbol]\",[],true,[]]",
            s1.len(),
            s1.len()
        )
    );
    assert_eq!(
        r2,
        format!(
            "[\"object\",true,{},{},\"{s2}\",\"{u2}\",\"object\",true,[],{n2},\"{n2}.0\",\"object\",true,[],true,\"object\",true,[],\"[object Symbol]\",[],true,[]]",
            s2.len(),
            s2.len()
        )
    );
    assert_ne!(r1, r2);
}

#[test]
fn object_proto_tostring_and_symbol_tostringtag_precedence_law() {
    let mut rng = 0x11_0001_5EED_0004u64;
    let tag1 = rand_ident(&mut rng, "TagA");
    let tag2 = rand_ident(&mut rng, "TagB");
    assert_ne!(tag1, tag2);

    let run = |tag: &str| -> String {
        let mut vm = new_browser_vm();
        let src = format!(
            r#"
            const ws = new String("abc");
            ws.name = "n";
            ws.message = "m";
            const wn = new Number(42);
            const wb = new Boolean(false);
            const wt = new String("xyz");
            wt[Symbol.toStringTag] = "{tag}";
            class TaggedStr extends String {{
                get [Symbol.toStringTag]() {{ return "{tag}_sub"; }}
            }}
            const wts = new TaggedStr("p");
            JSON.stringify([
                Object.prototype.toString.call(ws),
                Object.prototype.toString.call(wn),
                Object.prototype.toString.call(wb),
                Object.prototype.toString.call(wt),
                Object.prototype.toString.call(wts),
                Object.prototype.toString.call("raw"),
                Object.prototype.toString.call(7),
                Object.prototype.toString.call(true)
            ]);
            "#
        );
        let res = vm.eval_ts(&src).expect("Object.prototype.toString tag law");
        vm.format_word(res)
    };

    let r1 = run(&tag1);
    let r2 = run(&tag2);
    assert_eq!(
        r1,
        format!(
            "[\"[object String]\",\"[object Number]\",\"[object Boolean]\",\"[object {tag1}]\",\"[object {tag1}_sub]\",\"[object String]\",\"[object Number]\",\"[object Boolean]\"]"
        )
    );
    assert_eq!(
        r2,
        format!(
            "[\"[object String]\",\"[object Number]\",\"[object Boolean]\",\"[object {tag2}]\",\"[object {tag2}_sub]\",\"[object String]\",\"[object Number]\",\"[object Boolean]\"]"
        )
    );
    assert_ne!(r1, r2);
}

#[test]
fn subclass_extends_string_number_and_brand_check_laws() {
    let mut rng = 0x11_0001_5EED_0005u64;
    let s1 = format!("{}.{}", rand_ident(&mut rng, "S"), rand_ident(&mut rng, "X"));
    let s2 = format!("{}.{}", rand_ident(&mut rng, "T"), rand_ident(&mut rng, "Y"));
    let n1 = ((splitmix64(&mut rng) & 0xFF) | 3) as i64;
    let n2 = ((splitmix64(&mut rng) & 0xFF) | 3) as i64 + 11;

    let run = |s: &str, n: i64| -> String {
        let mut vm = new_browser_vm();
        let src = format!(
            r#"
            class SubS extends String {{}}
            class SubN extends Number {{}}
            class CustomS extends String {{
                toString() {{ return "override_{s}"; }}
            }}
            const ss = new SubS("{s}");
            const sn = new SubN({n});
            const cs = new CustomS("{s}");

            function throwsTypeErr(fn) {{
                try {{ fn(); return false; }} catch (e) {{ return e instanceof TypeError; }}
            }}

            JSON.stringify([
                ss instanceof SubS,
                ss instanceof String,
                ss.valueOf(),
                ss.toString(),
                ss.split("."),
                ss.slice(2),
                ss.toUpperCase(),
                ss.length,
                Object.keys(ss).length,
                sn instanceof SubN,
                sn instanceof Number,
                sn.valueOf(),
                sn.toFixed(1),
                sn.toString(10),
                Object.keys(sn),
                cs.valueOf(),
                cs.toUpperCase(),
                throwsTypeErr(() => String.prototype.valueOf.call({{}})),
                throwsTypeErr(() => String.prototype.toString.call(123)),
                throwsTypeErr(() => String.prototype.valueOf.call(new Number(1))),
                throwsTypeErr(() => Number.prototype.valueOf.call({{}})),
                throwsTypeErr(() => Number.prototype.toString.call("42")),
                throwsTypeErr(() => Number.prototype.toFixed.call(new String("1"))),
                throwsTypeErr(() => Boolean.prototype.valueOf.call({{}})),
                throwsTypeErr(() => Boolean.prototype.toString.call(new String("true"))),
                throwsTypeErr(() => Boolean.prototype.valueOf.call(1)),
                String.prototype.slice.call(12345, 1, 4),
                String.prototype.toUpperCase.call({{ toString() {{ return "{s}"; }} }}),
                throwsTypeErr(() => String.prototype.slice.call(null, 0)),
                throwsTypeErr(() => String.prototype.slice.call(undefined, 0)),
                throwsTypeErr(() => String.prototype.slice.call(Symbol("k"), 0))
            ]);
            "#
        );
        let res = vm.eval_ts(&src).expect("subclass & brand check law");
        vm.format_word(res)
    };

    let r1 = run(&s1, n1);
    let r2 = run(&s2, n2);
    let p1: Vec<&str> = s1.split('.').collect();
    let p2: Vec<&str> = s2.split('.').collect();
    assert_eq!(
        r1,
        format!(
            "[true,true,\"{s1}\",\"{s1}\",[\"{}\",\"{}\"],\"{}\",\"{}\",{},{},true,true,{n1},\"{n1}.0\",\"{n1}\",[],\"{s1}\",\"OVERRIDE_{}\",true,true,true,true,true,true,true,true,true,\"234\",\"{}\",true,true,true]",
            p1[0],
            p1[1],
            &s1[2..],
            s1.to_uppercase(),
            s1.len(),
            s1.len(),
            s1.to_uppercase(),
            s1.to_uppercase()
        )
    );
    assert_eq!(
        r2,
        format!(
            "[true,true,\"{s2}\",\"{s2}\",[\"{}\",\"{}\"],\"{}\",\"{}\",{},{},true,true,{n2},\"{n2}.0\",\"{n2}\",[],\"{s2}\",\"OVERRIDE_{}\",true,true,true,true,true,true,true,true,true,\"234\",\"{}\",true,true,true]",
            p2[0],
            p2[1],
            &s2[2..],
            s2.to_uppercase(),
            s2.len(),
            s2.len(),
            s2.to_uppercase(),
            s2.to_uppercase()
        )
    );
    assert_ne!(r1, r2);
}

#[test]
fn wrapper_custom_method_and_split_substr_law() {
    let mut rng = 0x11_0001_5EED_0006u64;
    let a1 = rand_ident(&mut rng, "Unknown");
    let b1 = rand_ident(&mut rng, "Tag");
    let a2 = rand_ident(&mut rng, "Browser");
    let b2 = rand_ident(&mut rng, "Ver");
    assert_ne!((&a1, &b1), (&a2, &b2));

    let run = |head: &str, tail: &str| -> String {
        let mut vm = new_browser_vm();
        let src = format!(
            r#"
            const b = new String("{head}.{tail}");
            b.Select = function(arg) {{
                const parts = this.split(".");
                return parts[0] + ":" + parts[1] + ":" + arg;
            }};
            const keys = Object.keys(b);
            JSON.stringify([
                typeof b,
                b.Select("ok"),
                b.substr(0, 4),
                Object.prototype.toString.call(b),
                keys.includes("Select"),
                keys.includes("valueOf"),
                keys.includes("toString"),
                keys.includes("length")
            ]);
            "#
        );
        let res = vm.eval_ts(&src).expect("wrapper custom method law");
        vm.format_word(res)
    };

    let r1 = run(&a1, &b1);
    let r2 = run(&a2, &b2);
    assert_eq!(
        r1,
        format!(
            "[\"object\",\"{a1}:{b1}:ok\",\"{}\",\"[object String]\",true,false,false,false]",
            &a1[..4]
        )
    );
    assert_eq!(
        r2,
        format!(
            "[\"object\",\"{a2}:{b2}:ok\",\"{}\",\"[object String]\",true,false,false,false]",
            &a2[..4]
        )
    );
    assert_ne!(r1, r2);
}

#[test]
fn wrapper_computed_key_and_loose_eq_counterfactual_law() {
    let mut rng = 0x11_0001_5EED_0007u64;
    let k1 = rand_ident(&mut rng, "KeyA");
    let k2 = rand_ident(&mut rng, "KeyB");
    let n1 = ((splitmix64(&mut rng) & 0xFF) | 7) as i64;
    let n2 = ((splitmix64(&mut rng) & 0xFF) | 7) as i64 + 13;
    assert_ne!((&k1, n1), (&k2, n2));

    let run = |k: &str, n: i64| -> String {
        let mut vm = new_browser_vm();
        let src = format!(
            r#"
            const ws = new String("{k}");
            const wn = new Number({n});
            const wb = new Boolean(true);
            const map = {{}};
            map[ws] = "hit_" + "{k}";
            map[wn] = {n} * 2;
            JSON.stringify([
                map[ws],
                map["{k}"],
                map[wn],
                map["{n}"],
                ws == "{k}",
                ws === "{k}",
                wn == {n},
                wn === {n},
                wb == true,
                wb == 1,
                wb === true,
                new String("{k}") == new String("{k}")
            ]);
            "#
        );
        let res = vm.eval_ts(&src).expect("wrapper computed key & loose eq law");
        vm.format_word(res)
    };

    let r1 = run(&k1, n1);
    let r2 = run(&k2, n2);
    assert_eq!(
        r1,
        format!(
            "[\"hit_{k1}\",\"hit_{k1}\",{},{},true,false,true,false,true,true,false,false]",
            n1 * 2,
            n1 * 2
        )
    );
    assert_eq!(
        r2,
        format!(
            "[\"hit_{k2}\",\"hit_{k2}\",{},{},true,false,true,false,true,true,false,false]",
            n2 * 2,
            n2 * 2
        )
    );
    assert_ne!(r1, r2);
}
