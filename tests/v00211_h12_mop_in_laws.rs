//! ECMA-262 Intrinsic MOP `[[HasProperty]]` (`in`/`Reflect.has`),
//! `Object.hasOwn` on built-in prototypes, and `Map`/`Set.prototype.size`
//! accessor descriptor counterfactual laws (`H12` Lane 1).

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
fn intrinsic_in_and_reflect_has_ctor_and_arrow_counterfactual_laws() {
    let mut rng = 0x12_0001_5EED_0001u64;
    let a = ((splitmix64(&mut rng) & 0x0FFF) | 10) as i64;
    let b = ((splitmix64(&mut rng) & 0x0FFF) | 10) as i64 + 29;
    assert_ne!(a, b);

    let run = |tag: i64| -> String {
        let mut vm = new_browser_vm();
        let src = format!(
            r#"
            class Box_{tag} {{
                static kind = "box_{tag}";
                static make() {{ return {tag}; }}
            }}
            const arrow = (x) => x + {tag};
            JSON.stringify([
                "prototype" in String,
                "fromCharCode" in String,
                "name" in String,
                "length" in String,
                Reflect.has(String, "prototype"),
                Reflect.has(String, "fromCharCode"),
                Reflect.has(String, "name"),
                "call" in String,
                "prototype" in arrow,
                Reflect.has(arrow, "prototype"),
                "name" in arrow,
                "length" in arrow,
                "call" in arrow,
                "prototype" in Map,
                "prototype" in Set,
                "from" in Array,
                "isArray" in Array,
                "species" in Symbol,
                Symbol.species in Array,
                "name" in Box_{tag},
                "prototype" in Box_{tag},
                "kind" in Box_{tag},
                "make" in Box_{tag},
                "missing_{tag}" in String,
                "missing_{tag}" in Box_{tag},
                Box_{tag}.make()
            ]);
            "#
        );
        let w = vm.eval_ts(&src).expect("eval intrinsic in/Reflect.has law");
        vm.format_word(w)
    };

    let r1 = run(a);
    let r2 = run(b);
    let expected = |tag: i64| {
        format!(
            "[true,true,true,true,true,true,true,true,false,false,true,true,true,true,true,true,true,true,true,true,true,true,true,false,false,{tag}]"
        )
    };
    assert_eq!(r1, expected(a));
    assert_eq!(r2, expected(b));
    assert_ne!(r1, r2);

    let mut vm_sec = new_browser_vm();
    let eval_in = vm_sec.eval_ts("'eval' in window");
    assert!(
        matches!(eval_in, Err(JsTrap::DynamicCodeForbidden)),
        "Policy A must forbid 'eval' in window, got {eval_in:?}"
    );
}

#[test]
fn builtin_proto_has_own_and_has_own_property_counterfactual_laws() {
    let mut rng = 0x12_0001_5EED_0002u64;
    let m1 = format!("missing_{:x}", splitmix64(&mut rng) & 0xFFFF_FFFF);
    let m2 = format!("missing_{:x}", splitmix64(&mut rng) & 0xFFFF_FFFF);
    assert_ne!(m1, m2);

    let run = |missing: &str| -> String {
        let mut vm = new_browser_vm();
        let src = format!(
            r#"
            // Touch inherited Object.prototype.hasOwnProperty on String.prototype
            // BEFORE checking Object.hasOwn to ensure slot caching never leaks as own.
            const touched = typeof String.prototype.hasOwnProperty;
            const hop = Object.prototype.hasOwnProperty;
            JSON.stringify([
                touched,
                Object.hasOwn(String.prototype, "slice"),
                Object.hasOwn(String.prototype, "trim"),
                Object.hasOwn(String.prototype, "toString"),
                hop.call(String.prototype, "trim"),
                hop.call(String.prototype, "constructor"),
                Object.hasOwn(String.prototype, "hasOwnProperty"),
                hop.call(String.prototype, "hasOwnProperty"),
                Object.hasOwn(String.prototype, "{missing}"),
                Object.hasOwn(Array.prototype, "map"),
                Object.hasOwn(Array.prototype, Symbol.iterator),
                Object.hasOwn(Array.prototype, Symbol.unscopables),
                Object.hasOwn(Map.prototype, "get"),
                Object.hasOwn(Map.prototype, "size"),
                Object.hasOwn(Map.prototype, Symbol.toStringTag),
                Object.hasOwn(Map.prototype, "hasOwnProperty"),
                Object.hasOwn(Set.prototype, "add"),
                Object.hasOwn(Set.prototype, "size"),
                Object.hasOwn(Object.prototype, "hasOwnProperty"),
                "{missing}"
            ]);
            "#
        );
        let w = vm.eval_ts(&src).expect("eval builtin proto hasOwn law");
        vm.format_word(w)
    };

    let r1 = run(&m1);
    let r2 = run(&m2);
    let expected = |missing: &str| {
        format!(
            "[\"function\",true,true,true,true,true,false,false,false,true,true,true,true,true,true,false,true,true,true,\"{missing}\"]"
        )
    };
    assert_eq!(r1, expected(&m1));
    assert_eq!(r2, expected(&m2));
    assert_ne!(r1, r2);
}

#[test]
fn map_and_set_size_accessor_descriptor_and_brand_check_laws() {
    let mut rng = 0x12_0001_5EED_0003u64;
    let k1 = ((splitmix64(&mut rng) & 0x0FFF) | 10) as i64;
    let k2 = ((splitmix64(&mut rng) & 0x0FFF) | 10) as i64 + 41;
    assert_ne!(k1, k2);

    let run = |base: i64| -> String {
        let mut vm = new_browser_vm();
        let src = format!(
            r#"
            const md = Object.getOwnPropertyDescriptor(Map.prototype, "size");
            const sd = Object.getOwnPropertyDescriptor(Set.prototype, "size");
            const m = new Map([["a", {base}], ["b", {base} + 1]]);
            const s = new Set([{base}, {base} + 1, {base} + 2]);
            const pm = new Proxy(new Map([["x", {base}]]), {{}});
            const ps = new Proxy(new Set([{base}, {base} + 5]), {{}});
            const catchBrand = (fn, recv) => {{
                try {{ fn.call(recv); return "no-throw"; }}
                catch (e) {{ return e instanceof TypeError ? "TypeError" : e.name; }}
            }};
            JSON.stringify([
                typeof md.get,
                md.set === undefined,
                md.enumerable,
                md.configurable,
                typeof sd.get,
                sd.set === undefined,
                sd.enumerable,
                sd.configurable,
                md.get.call(m),
                sd.get.call(s),
                md.get.call(pm),
                sd.get.call(ps),
                catchBrand(md.get, {{}}),
                catchBrand(md.get, s),
                catchBrand(md.get, null),
                catchBrand(md.get, undefined),
                catchBrand(sd.get, {{}}),
                catchBrand(sd.get, m),
                catchBrand(sd.get, 42),
                m.get("a")
            ]);
            "#
        );
        let w = vm.eval_ts(&src).expect("eval Map/Set size accessor law");
        vm.format_word(w)
    };

    let r1 = run(k1);
    let r2 = run(k2);
    let expected = |base: i64| {
        format!(
            "[\"function\",true,false,true,\"function\",true,false,true,2,3,1,2,\"TypeError\",\"TypeError\",\"TypeError\",\"TypeError\",\"TypeError\",\"TypeError\",\"TypeError\",{base}]"
        )
    };
    assert_eq!(r1, expected(k1));
    assert_eq!(r2, expected(k2));
    assert_ne!(r1, r2);
}
