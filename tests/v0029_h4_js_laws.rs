#![forbid(unsafe_code)]

use blindbrowser::html5_tree::parse_html5;
use blindbrowser::{JsPolicy, JsTrap, RegVm};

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
fn law1_prepare_call_frame_stack_growth_slot_clearing_counterfactual() {
    let mut rng = 0x5630_3032_3948_3401u64;
    let s1 = (splitmix64(&mut rng) & 0xFFFF) + 101;
    let s2 = (splitmix64(&mut rng) & 0xFFFF) + 70_101;
    assert_ne!(s1, s2);

    let run_case = |seed: u64| -> String {
        let mut vm = new_vm();
        let mut doc = parse_html5("<!doctype html><html><body></body></html>");
        let src = format!(
            r#"
            function growStack(a0, a1, a2, a3, a4, a5, a6, a7) {{
                let l0 = a0 + 1, l1 = a1 + 2, l2 = a2 + 3, l3 = a3 + 4;
                let l4 = a4 + 5, l5 = a5 + 6, l6 = a6 + 7, l7 = a7 + 8;
                let l8 = l0 + l1, l9 = l2 + l3, l10 = l4 + l5, l11 = l6 + l7;
                let l12 = l8 + l9 + 11, l13 = l10 + l11 + 13;
                let l14 = l12 + l13 + 17, l15 = l14 + 19;
                return l15 + l0 + l7;
            }}
            function probeOmitted(x, y, z, w, p4, p5, p6, p7) {{
                var u0, u1, u2, u3, u4, u5, u6, u7;
                var u8, u9, u10, u11, u12, u13, u14, u15;
                var u16, u17, u18, u19, u20, u21, u22, u23;
                const argsOk =
                    y === undefined && z === undefined && w === undefined &&
                    p4 === undefined && p5 === undefined &&
                    p6 === undefined && p7 === undefined;
                const varsOk =
                    u0 === undefined && u5 === undefined &&
                    u12 === undefined && u23 === undefined;
                return `${{x}}:${{argsOk}}:${{varsOk}}:${{typeof y}}:${{typeof u15}}`;
            }}
            function nestedDriver(v) {{
                const g = growStack(v, v + 1, v + 2, v + 3, v + 4, v + 5, v + 6, v + 7);
                const p = probeOmitted(v);
                return `${{g}}|${{p}}`;
            }}
            const topGrow = growStack({seed}, {seed} + 1, {seed} + 2, {seed} + 3,
                                      {seed} + 4, {seed} + 5, {seed} + 6, {seed} + 7);
            const topProbe = probeOmitted({seed});
            const nested = nestedDriver({seed} + 5);
            `${{topGrow}}|${{topProbe}}|${{nested}}`
            "#
        );
        let res = vm.eval_ts_with_doc(&src, Some(&mut doc)).expect("law1 eval");
        vm.format_word(res)
    };

    let r1 = run_case(s1);
    let r2 = run_case(s2);
    assert!(r1.contains(&format!("|{s1}:true:true:undefined:undefined|")), "r1={r1}");
    assert!(r2.contains(&format!("|{s2}:true:true:undefined:undefined|")), "r2={r2}");
    assert!(r1.ends_with(&format!("|{}:true:true:undefined:undefined", s1 + 5)), "r1={r1}");
    assert!(r2.ends_with(&format!("|{}:true:true:undefined:undefined", s2 + 5)), "r2={r2}");
    assert_ne!(r1, r2);
}

#[test]
fn law2_elem_and_document_constructor_webidl_ce_setprototypeof_counterfactual() {
    let mut rng = 0x5630_3032_3948_3402u64;
    let s1 = (splitmix64(&mut rng) & 0xFFFF) + 211;
    let s2 = (splitmix64(&mut rng) & 0xFFFF) + 80_211;
    assert_ne!(s1, s2);

    let run_case = |seed: u64| -> String {
        let mut vm = new_vm();
        let mut doc = parse_html5(
            "<!doctype html><html><body><input id='inp'><a id='lnk'>x</a><div id='dv'></div>\
             </body></html>",
        );
        let ce_tag = format!("x-widget-{seed:x}");
        let src = format!(
            r#"
            const inp = document.getElementById("inp");
            const lnk = document.getElementById("lnk");
            const dv = document.getElementById("dv");
            const desc = Object.getOwnPropertyDescriptor(inp.constructor.prototype, "value");
            const descOk = desc === undefined || typeof desc === "object";
            const webidlOk =
                inp.constructor === HTMLInputElement &&
                (inp instanceof HTMLElement) &&
                lnk.constructor === HTMLAnchorElement &&
                dv.constructor === HTMLDivElement &&
                (dv instanceof HTMLElement) &&
                document.constructor === HTMLDocument;
            const instOk =
                (inp instanceof inp.constructor) &&
                (lnk instanceof lnk.constructor) &&
                (lnk instanceof HTMLElement) &&
                (lnk instanceof Element) &&
                (dv instanceof dv.constructor) &&
                (document instanceof document.constructor) &&
                (document instanceof Document);

            class CustomWidget_{seed} extends HTMLElement {{
                ident() {{ return "{ce_tag}"; }}
            }}
            customElements.define("{ce_tag}", CustomWidget_{seed});
            const ce = document.createElement("{ce_tag}");
            const ceOk =
                ce.constructor === CustomWidget_{seed} &&
                (ce instanceof CustomWidget_{seed}) &&
                ce.ident() === "{ce_tag}";

            class OverrideCtor_{seed} extends HTMLElement {{}}
            OverrideCtor_{seed}.prototype.badge = "proto_{seed}";
            Object.setPrototypeOf(dv, OverrideCtor_{seed}.prototype);
            const setProtoOk =
                dv.constructor === OverrideCtor_{seed} &&
                dv.badge === "proto_{seed}" &&
                (dv instanceof OverrideCtor_{seed});

            [descOk, webidlOk, instOk, ceOk, setProtoOk, ce.ident(), dv.badge].join(":")
            "#
        );
        let res = vm.eval_ts_with_doc(&src, Some(&mut doc)).expect("law2 eval");
        vm.format_word(res)
    };

    let r1 = run_case(s1);
    let r2 = run_case(s2);
    assert_eq!(r1, format!("true:true:true:true:true:x-widget-{s1:x}:proto_{s1}"));
    assert_eq!(r2, format!("true:true:true:true:true:x-widget-{s2:x}:proto_{s2}"));
    assert_ne!(r1, r2);
}

#[test]
fn law3_primordial_core_immutability_preserved_counterfactual() {
    let mut rng = 0x5630_3032_3948_3403u64;
    let s1 = (splitmix64(&mut rng) & 0xFFFF) + 317;
    let s2 = (splitmix64(&mut rng) & 0xFFFF) + 90_317;
    assert_ne!(s1, s2);

    let run_case = |seed: u64| -> String {
        let mut vm = new_vm();
        let mut doc = parse_html5("<!doctype html><html><body></body></html>");
        let attacks = [
            format!("String.prototype.contains = function() {{ return {seed}; }};"),
            format!("Array.prototype.firstObject = {seed};"),
            format!(
                "Object.defineProperty(String.prototype, \"contains\", {{ value: () => {seed} }});"
            ),
            format!(
                "Object.defineProperty(Array.prototype, \"firstObject\", {{ value: {seed} }});"
            ),
        ];
        let mut blocked = 0usize;
        for atk in attacks {
            let err = vm.eval_ts_with_doc(&atk, Some(&mut doc));
            assert!(
                matches!(err, Err(JsTrap::PrototypePollutionBlocked)),
                "expected PrototypePollutionBlocked for `{atk}`, got {err:?}"
            );
            blocked += 1;
        }
        let check = format!(
            r#"
            const localObj = {{ val: {seed} }};
            `${{typeof "".contains}}:${{typeof [].firstObject}}:${{localObj.val}}`
            "#
        );
        let res = vm.eval_ts_with_doc(&check, Some(&mut doc)).expect("law3 check");
        format!("{blocked}:{}", vm.format_word(res))
    };

    let r1 = run_case(s1);
    let r2 = run_case(s2);
    assert_eq!(r1, format!("4:undefined:undefined:{s1}"));
    assert_eq!(r2, format!("4:undefined:undefined:{s2}"));
    assert_ne!(r1, r2);
}
