//! ECMA-262 Sec 10.2.5 / 15.3 / 15.8 non-constructible function `.prototype === undefined`
//! SSOT counterfactual laws (`H16` Lane 1).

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
fn arrow_and_async_fn_have_undefined_prototype_and_inertia_fa_law() {
    let mut rng = 0x16_0001_5EED_CAFEu64;
    let s1 = ((splitmix64(&mut rng) & 0x0FFF) | 11) as i64;
    let s2 = ((splitmix64(&mut rng) & 0x0FFF) | 11) as i64 + 37;
    assert_ne!(s1, s2);

    let run = |seed: i64| -> String {
        let mut vm = new_browser_vm();
        let src = format!(
            r#"
            function Fa(e) {{
                return typeof e === "function" && e.length <= 1 && e.prototype === void 0;
            }}
            const arrow = (e) => e + {seed};
            const arrow0 = () => {seed};
            const asyncFn = async function(e) {{ return e + {seed}; }};
            const asyncArrow = async (e) => e + {seed};
            function reg(e) {{ this.v = e + {seed}; }}
            function* gen() {{ yield {seed}; }}
            async function* agen() {{ yield {seed}; }}
            class Box {{
                constructor(x) {{ this.x = x + {seed}; }}
                m(x) {{ return x + {seed}; }}
            }}
            const inst = new reg(3);
            const box = new Box(5);
            JSON.stringify([
                arrow.prototype === undefined,
                arrow0.prototype === undefined,
                asyncFn.prototype === undefined,
                asyncArrow.prototype === undefined,
                !("prototype" in arrow),
                !("prototype" in asyncFn),
                !("prototype" in asyncArrow),
                Object.getOwnPropertyDescriptor(arrow, "prototype") === undefined,
                Object.getOwnPropertyDescriptor(asyncFn, "prototype") === undefined,
                Object.getOwnPropertyDescriptor(asyncArrow, "prototype") === undefined,
                Fa(arrow),
                Fa(asyncFn),
                Fa(asyncArrow),
                reg.prototype !== undefined,
                reg.prototype.constructor === reg,
                inst instanceof reg,
                gen.prototype !== undefined,
                agen.prototype !== undefined,
                Box.prototype !== undefined,
                box instanceof Box,
                Box.prototype.m.prototype === undefined,
                "prototype" in reg,
                Object.getOwnPropertyDescriptor(reg, "prototype") !== undefined,
                Fa(reg),
                Fa(gen),
                Fa(agen),
                Fa(Box),
                inst.v,
                box.x
            ]);
            "#
        );
        let w = vm.eval_ts(&src).expect("eval arrow/async prototype law");
        vm.format_word(w)
    };

    let r1 = run(s1);
    let r2 = run(s2);
    let expected = |seed: i64| {
        format!(
            "[true,true,true,true,true,true,true,true,true,true,true,true,true,true,true,true,true,true,true,true,true,true,true,false,false,false,false,{},{}]",
            seed + 3,
            seed + 5
        )
    };
    assert_eq!(r1, expected(s1));
    assert_eq!(r2, expected(s2));
    assert_ne!(r1, r2);
}

#[test]
fn explicit_arrow_prototype_write_is_isolated_to_own_props() {
    let mut rng = 0x16_0002_DEAD_BEEFu64;
    let s1 = ((splitmix64(&mut rng) & 0x0FFF) | 17) as i64;
    let s2 = ((splitmix64(&mut rng) & 0x0FFF) | 17) as i64 + 53;
    assert_ne!(s1, s2);

    let run = |seed: i64| -> String {
        let mut vm = new_browser_vm();
        let src = format!(
            r#"
            const a = () => 1;
            const b = () => 2;
            const af = async function() {{ return 3; }};
            const af2 = async function() {{ return 4; }};
            const beforeA = a.prototype === undefined;
            const beforeAf = af.prototype === undefined;
            a.prototype = {seed};
            af.prototype = {seed} + 1;
            const bracketKey = "prototype";
            const c = () => 5;
            c[bracketKey] = {seed} + 2;
            JSON.stringify([
                beforeA,
                beforeAf,
                a.prototype,
                b.prototype === undefined,
                af.prototype,
                af2.prototype === undefined,
                c.prototype,
                a.prototype !== b.prototype,
                af.prototype !== af2.prototype
            ]);
            "#
        );
        let w = vm.eval_ts(&src).expect("eval explicit arrow prototype write law");
        vm.format_word(w)
    };

    let r1 = run(s1);
    let r2 = run(s2);
    let expected = |seed: i64| {
        format!(
            "[true,true,{},true,{},true,{},true,true]",
            seed,
            seed + 1,
            seed + 2
        )
    };
    assert_eq!(r1, expected(s1));
    assert_eq!(r2, expected(s2));
    assert_ne!(r1, r2);
}

#[test]
fn arrow_prototype_read_inside_loop_stays_undefined_without_ic_poison() {
    let mut rng = 0x16_0003_C0DE_1234u64;
    let s1 = ((splitmix64(&mut rng) & 0x00FF) | 5) as i64;
    let s2 = ((splitmix64(&mut rng) & 0x00FF) | 5) as i64 + 19;
    assert_ne!(s1, s2);

    let run = |seed: i64| -> String {
        let mut vm = new_browser_vm();
        let src = format!(
            r#"
            const arr = (x) => x + {seed};
            const reg = function(x) {{ return x + {seed}; }};
            const list = [arr, reg, arr, reg, arr, reg];
            let arrowUndef = 0;
            let regDef = 0;
            for (let i = 0; i < list.length; i++) {{
                if (list[i].prototype === undefined) arrowUndef++;
                else regDef++;
            }}
            JSON.stringify([arrowUndef, regDef, arr.prototype === undefined, reg.prototype !== undefined, reg(1), arr(1)]);
            "#
        );
        let w = vm.eval_ts(&src).expect("eval polymorphic prototype loop law");
        vm.format_word(w)
    };

    let r1 = run(s1);
    let r2 = run(s2);
    assert_eq!(r1, format!("[3,3,true,true,{},{}]", s1 + 1, s1 + 1));
    assert_eq!(r2, format!("[3,3,true,true,{},{}]", s2 + 1, s2 + 1));
    assert_ne!(r1, r2);
}
