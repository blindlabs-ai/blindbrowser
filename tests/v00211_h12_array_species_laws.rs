//! SplitMix64 counterfactual laws for ECMA-262 `Symbol.isConcatSpreadable` and `ArraySpeciesCreate` (`Symbol.species`).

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

#[test]
fn is_concat_spreadable_array_and_array_like_counterfactual_law() {
    let mut rng = 0x4120_5900_0000_0001u64;
    let a1 = ((splitmix64(&mut rng) & 0x03FF) + 10) as i64;
    let b1 = ((splitmix64(&mut rng) & 0x03FF) + 10) as i64;
    let a2 = ((splitmix64(&mut rng) & 0x03FF) + 2000) as i64;
    let b2 = ((splitmix64(&mut rng) & 0x03FF) + 2000) as i64;
    assert_ne!((a1, b1), (a2, b2));

    let eval_case = |a: i64, b: i64| -> String {
        let mut vm = new_browser_vm();
        let src = format!(
            r#"
            const arrFalse = [{a}, {b}];
            arrFalse[Symbol.isConcatSpreadable] = false;
            const selfWrap = arrFalse.concat();
            const withArg = arrFalse.concat([{a} + 1]);

            const arrUndef = [{a}, {b}];
            arrUndef[Symbol.isConcatSpreadable] = undefined;
            const undefSpread = [].concat(arrUndef);

            const likeTrue = {{ 0: {a} + 2, 1: {b} + 3, length: 2, [Symbol.isConcatSpreadable]: true }};
            const likePlain = {{ 0: {a} + 4, length: 1 }};
            const likeSparse = {{ 0: {a} + 5, 2: {b} + 6, length: 3, [Symbol.isConcatSpreadable]: 1 }};
            const resLike = [0].concat(likeTrue, likePlain);
            const resSparse = [].concat(likeSparse);

            JSON.stringify([
                selfWrap.length === 1 && selfWrap[0] === arrFalse,
                withArg.length === 2 && withArg[0] === arrFalse && withArg[1] === {a} + 1,
                undefSpread.length === 2 && undefSpread[0] === {a} && undefSpread[1] === {b},
                resLike.length === 4 && resLike[0] === 0 && resLike[1] === {a} + 2 && resLike[2] === {b} + 3 && resLike[3] === likePlain,
                resSparse.length === 3 && resSparse[0] === {a} + 5 && !(1 in resSparse) && resSparse[2] === {b} + 6,
                resLike[1] + resLike[2]
            ]);
            "#
        );
        let res = vm.eval_ts(&src).expect("isConcatSpreadable eval");
        vm.format_word(res)
    };

    let r1 = eval_case(a1, b1);
    let r2 = eval_case(a2, b2);
    assert_eq!(r1, format!("[true,true,true,true,true,{}]", a1 + 2 + b1 + 3));
    assert_eq!(r2, format!("[true,true,true,true,true,{}]", a2 + 2 + b2 + 3));
    assert_ne!(r1, r2);
}

#[test]
fn array_species_custom_object_all_five_methods_counterfactual_law() {
    let mut rng = 0x4120_5900_0000_0002u64;
    let v1 = ((splitmix64(&mut rng) & 0x0FFF) + 5) as i64;
    let t1 = ((splitmix64(&mut rng) & 0x0FFF) + 100) as i64;
    let v2 = ((splitmix64(&mut rng) & 0x0FFF) + 5000) as i64;
    let t2 = ((splitmix64(&mut rng) & 0x0FFF) + 6000) as i64;
    assert_ne!((v1, t1), (v2, t2));

    let eval_case = |v: i64, tag: i64| -> String {
        let mut vm = new_browser_vm();
        let src = format!(
            r#"
            function makeCustomArr(seed) {{
                const arr = [seed, seed + 1, seed + 2];
                arr.constructor = {{
                    [Symbol.species]: function() {{ return {{ foo: {tag} }}; }}
                }};
                return arr;
            }}
            const c = makeCustomArr({v}).concat([99]);
            const f = makeCustomArr({v}).filter(x => x !== {v} + 1);
            const m = makeCustomArr({v}).map(x => x * 2);
            const sl = makeCustomArr({v}).slice(1, 3);
            const spTarget = makeCustomArr({v});
            const sp = spTarget.splice(1, 2, 777);

            JSON.stringify([
                c.foo === {tag} && !(c instanceof Array) && c[0] === {v} && c[3] === 99 && c.length === 4,
                f.foo === {tag} && !(f instanceof Array) && f[0] === {v} && f[1] === {v} + 2,
                m.foo === {tag} && !(m instanceof Array) && m[0] === {v} * 2 && m[1] === ({v} + 1) * 2 && m[2] === ({v} + 2) * 2,
                sl.foo === {tag} && !(sl instanceof Array) && sl[0] === {v} + 1 && sl[1] === {v} + 2 && sl.length === 2,
                sp.foo === {tag} && !(sp instanceof Array) && sp[0] === {v} + 1 && sp[1] === {v} + 2 && sp.length === 2,
                spTarget.length === 2 && spTarget[0] === {v} && spTarget[1] === 777,
                c.foo + m[0]
            ]);
            "#
        );
        let res = vm.eval_ts(&src).expect("custom species all 5 eval");
        vm.format_word(res)
    };

    let r1 = eval_case(v1, t1);
    let r2 = eval_case(v2, t2);
    assert_eq!(r1, format!("[true,true,true,true,true,true,{}]", t1 + v1 * 2));
    assert_eq!(r2, format!("[true,true,true,true,true,true,{}]", t2 + v2 * 2));
    assert_ne!(r1, r2);
}

#[test]
fn array_species_nullish_fallback_and_non_ctor_type_error_law() {
    let mut rng = 0x4120_5900_0000_0003u64;
    let x1 = ((splitmix64(&mut rng) & 0x03FF) + 1) as i64;
    let x2 = ((splitmix64(&mut rng) & 0x03FF) + 2000) as i64;
    assert_ne!(x1, x2);

    let eval_case = |x: i64| -> String {
        let mut vm = new_browser_vm();
        let src = format!(
            r#"
            function withSpecies(spVal) {{
                const a = [{x}, {x} + 1, {x} + 2];
                a.constructor = {{ [Symbol.species]: spVal }};
                return a;
            }}
            const nullOk = [
                withSpecies(null).concat([9]),
                withSpecies(null).filter(() => true),
                withSpecies(null).map(v => v + 1),
                withSpecies(null).slice(0, 2),
                withSpecies(null).splice(0, 1)
            ].every(r => Array.isArray(r) && r instanceof Array);

            const undefOk = [
                withSpecies(undefined).concat([9]),
                withSpecies(undefined).filter(() => true),
                withSpecies(undefined).map(v => v + 1),
                withSpecies(undefined).slice(0, 2),
                withSpecies(undefined).splice(0, 1)
            ].every(r => Array.isArray(r) && r instanceof Array);

            const ctorUndef = [{x}, {x} + 1];
            ctorUndef.constructor = undefined;
            const ctorUndefOk = Array.isArray(ctorUndef.map(v => v)) && ctorUndef.slice(0, 1)[0] === {x};

            const badSpeciesThrows = [{{}}, 123, Math.max].every(bad => {{
                return ["concat", "filter", "map", "slice", "splice"].every(m => {{
                    try {{
                        const a = [{x}, {x} + 1];
                        a.constructor = {{ [Symbol.species]: bad }};
                        a[m](x => x);
                        return false;
                    }} catch (e) {{
                        return e instanceof TypeError;
                    }}
                }});
            }});

            let primCtorThrows = false;
            try {{
                const p = [{x}];
                p.constructor = 42;
                p.map(v => v);
            }} catch (e) {{
                primCtorThrows = e instanceof TypeError;
            }}

            JSON.stringify([nullOk, undefOk, ctorUndefOk, badSpeciesThrows, primCtorThrows, withSpecies(null).map(v => v + 1)[0]]);
            "#
        );
        let res = vm.eval_ts(&src).expect("fallback and type error eval");
        vm.format_word(res)
    };

    let r1 = eval_case(x1);
    let r2 = eval_case(x2);
    assert_eq!(r1, format!("[true,true,true,true,true,{}]", x1 + 1));
    assert_eq!(r2, format!("[true,true,true,true,true,{}]", x2 + 1));
    assert_ne!(r1, r2);
}

#[test]
fn class_myarr_extends_array_species_all_five_methods_law() {
    let mut rng = 0x4120_5900_0000_0004u64;
    let s1 = ((splitmix64(&mut rng) & 0x03FF) + 3) as i64;
    let s2 = ((splitmix64(&mut rng) & 0x03FF) + 3000) as i64;
    assert_ne!(s1, s2);

    let eval_case = |s: i64| -> String {
        let mut vm = new_browser_vm();
        let src = format!(
            r#"
            class MyArr extends Array {{}}
            class PlainSpeciesArr extends Array {{
                static get [Symbol.species]() {{ return Array; }}
            }}
            const a = new MyArr({s}, {s} + 1, {s} + 2);
            const c = a.concat([9]);
            const f = a.filter(v => v > {s});
            const m = a.map(v => v * 3);
            const sl = a.slice(1);
            const spTarget = new MyArr({s}, {s} + 1, {s} + 2);
            const sp = spTarget.splice(0, 2);

            const p = new PlainSpeciesArr({s}, {s} + 1);
            const pm = p.map(v => v + 10);

            JSON.stringify([
                MyArr[Symbol.species] === MyArr,
                c instanceof MyArr && c.length === 4 && c[3] === 9,
                f instanceof MyArr && f.length === 2 && f[0] === {s} + 1,
                m instanceof MyArr && m.length === 3 && m[0] === {s} * 3,
                sl instanceof MyArr && sl.length === 2 && sl[0] === {s} + 1,
                sp instanceof MyArr && sp.length === 2 && sp[0] === {s},
                !(pm instanceof PlainSpeciesArr) && pm instanceof Array && pm[0] === {s} + 10,
                m[0] + pm[0]
            ]);
            "#
        );
        let res = vm.eval_ts(&src).expect("MyArr extends Array eval");
        vm.format_word(res)
    };

    let r1 = eval_case(s1);
    let r2 = eval_case(s2);
    assert_eq!(r1, format!("[true,true,true,true,true,true,true,{}]", s1 * 3 + s1 + 10));
    assert_eq!(r2, format!("[true,true,true,true,true,true,true,{}]", s2 * 3 + s2 + 10));
    assert_ne!(r1, r2);
}
