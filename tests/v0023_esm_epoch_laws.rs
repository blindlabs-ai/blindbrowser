//! Counterfactual ECMA-262, EffectMask GVN, DynamicImport, Object-Literal
//! __proto__, Date.prototype.set*, and Annex B escape/unescape laws for v0.0.2.3.

#![forbid(unsafe_code)]

use blindbrowser::{
    reg_bytecode::{Inst, RegOp},
    JsPolicy, JsTrap, JsVal, NetCapability, RegVm,
};

fn new_browser_vm() -> RegVm {
    let mut vm = RegVm::new(JsPolicy::browser_default());
    vm.install_web_apis();
    vm
}

fn eval_str(vm: &mut RegVm, src: &str) -> String {
    let w = vm.eval_ts(src).expect("eval_ts");
    vm.format_word(w)
}

#[test]
fn law1_gvn_valueof_hostile_soundness_and_pure_commutativity() {
    assert_eq!(RegVm::new(JsPolicy::default()).heap_len(), 0);
    let mut vm = new_browser_vm();
    let res = eval_str(
        &mut vm,
        r#"
        let n = 0;
        const o = { valueOf() { return ++n; } };
        const bitOrSum = (o | 0) + (o | 0);
        let m = 0;
        const p = { valueOf() { return ++m; } };
        const bitAndSum = (p & 3) + (p & 3);
        let k = 0;
        const q = { valueOf() { return ++k; } };
        const arithSum = (+q) + (+q);
        const a = 42;
        const b = "42";
        const eqLR = (a === b);
        const eqRL = (b === a);
        const t1 = typeof o;
        const t2 = typeof o;
        [bitOrSum, n, bitAndSum, m, arithSum, k, eqLR === eqRL, t1 === t2, t1].join("|")
        "#,
    );
    assert_eq!(res, "3|2|3|2|3|2|true|true|object");

    let mut vm_pure = RegVm::new(JsPolicy::default());
    let pure_w = vm_pure
        .eval_ts("let c=0; const o={valueOf(){return ++c;}}; (o|0)+(o|0)")
        .expect("hostile valueOf");
    let pure_one = vm_pure
        .eval_ts("let d=0; const p={valueOf(){return ++d;}}; (p|0)+(1|0)")
        .expect("single valueOf");
    assert_ne!(vm_pure.word_to_jsval(pure_w), vm_pure.word_to_jsval(pure_one));
}

#[test]
fn law2_gvn_dominator_guard_hoist_impossibility_and_disjoint_masks() {
    assert_eq!(RegVm::new(JsPolicy::default()).heap_len(), 0);
    let mut vm = RegVm::new(JsPolicy::default());
    let out = eval_str(
        &mut vm,
        r#"
        var gVal = 10;
        function testDisjointAndGuards(cond, seed) {
            let upv = seed;
            const bumpUpv = () => { upv += 5; return upv; };
            const g1 = gVal;
            bumpUpv();
            const g2 = gVal;
            gVal = 99;
            const g3 = gVal;

            let branchLocal = 7;
            if (cond) {
                branchLocal = 111;
            }
            const afterIf = branchLocal;

            let loopAcc = 0;
            for (let i = 0; i < 4; i++) {
                const c = 100;
                loopAcc += c + i;
            }

            let caught = 0;
            let preTry = 10;
            try {
                preTry = 77;
                throw new Error("boom");
            } catch (e) {
                caught = preTry + 1;
            }
            const u1 = upv;
            gVal = 200;
            const u2 = upv;
            return [g1, g2, g3, afterIf, loopAcc, caught, u1, u2, gVal].join("|");
        }
        testDisjointAndGuards(false, 20) + "::" + testDisjointAndGuards(true, 20)
        "#,
    );
    assert_eq!(
        out,
        "10|10|99|7|406|78|25|25|200::200|200|99|111|406|78|25|25|200"
    );

    let r_false = eval_str(&mut vm, "testDisjointAndGuards(false, 1)");
    let r_true = eval_str(&mut vm, "testDisjointAndGuards(true, 1)");
    assert_ne!(r_false, r_true);
}

#[test]
fn law3_gvn_closure_open_upval_reload_and_for_loop_range_isolation() {
    assert_eq!(RegVm::new(JsPolicy::default()).heap_len(), 0);
    let mut vm = RegVm::new(JsPolicy::default());
    let out = eval_str(
        &mut vm,
        r#"
        function openUpvalReload() {
            let x = 1;
            const mutator = () => { x = 42; };
            mutator();
            const y = 1;
            return x + ":" + y;
        }
        function forLoopRangePhi() {
            let total = 0;
            for (let i = 0; i < 5; i++) {
                const k = 3;
                total += i + k;
            }
            return total;
        }
        openUpvalReload() + "|" + forLoopRangePhi()
        "#,
    );
    assert_eq!(out, "42:1|25");
    let x_val = eval_str(&mut vm, "(() => { let x = 1; (() => { x = 42; })(); return x; })()");
    let y_val = eval_str(&mut vm, "(() => { let x = 1; (() => { x = 42; })(); const y = 1; return y; })()");
    assert_ne!(x_val, y_val);
}

#[test]
fn law4_dynamic_import_relative_resolution_lazy_eval_and_circular() {
    assert_eq!(RegVm::new(JsPolicy::default()).heap_len(), 0);
    let mut vm = new_browser_vm();
    vm.set_page_url("https://app.test/app/index.html");
    vm.register_module_source(
        "https://app.test/app/sub/helper.js".to_string(),
        "export const tag = 'helper-ok'; export function mul(a, b) { return a * b; }".to_string(),
    );
    vm.register_module_source(
        "https://app.test/shared.js".to_string(),
        "export const sharedVal = 77;".to_string(),
    );
    vm.register_module_source(
        "https://app.test/app/sub/dep_a.js".to_string(),
        "import { bVal } from './dep_b.js'; export const aVal = 10 + (bVal || 0);".to_string(),
    );
    vm.register_module_source(
        "https://app.test/app/sub/dep_b.js".to_string(),
        "import { aVal } from './dep_a.js'; export const bVal = 5; export const seenA = aVal;".to_string(),
    );
    vm.register_module_source(
        "https://app.test/app/sub/entry.js".to_string(),
        r#"
        import { sharedVal } from "../../shared.js";
        import { aVal, } from "./dep_a.js";
        globalThis.__dynOut = "unset";
        globalThis.__missOut = "unset";
        import("./helper.js").then((ns) => {
            globalThis.__dynOut = ns.tag + ":" + ns.mul(6, 7) + ":" + sharedVal + ":" + aVal;
        });
        import("./missing.js").catch((err) => {
            globalThis.__missOut = String(err);
        });
        "#
        .to_string(),
    );
    let entry_src = r#"
        import { sharedVal } from "../../shared.js";
        import { aVal } from "./dep_a.js";
        globalThis.__dynOut = "unset";
        globalThis.__missOut = "unset";
        import("./helper.js").then((ns) => {
            globalThis.__dynOut = ns.tag + ":" + ns.mul(6, 7) + ":" + sharedVal + ":" + aVal;
        });
        import("./missing.js").catch((err) => {
            globalThis.__missOut = String(err);
        });
    "#;
    vm.eval_module("https://app.test/app/sub/entry.js", entry_src)
        .expect("eval entry module");
    let dyn_out = eval_str(&mut vm, "globalThis.__dynOut");
    let miss_out = eval_str(&mut vm, "globalThis.__missOut");
    assert_eq!(dyn_out, "helper-ok:42:77:15");
    assert!(miss_out.contains("TypeError"));
    assert_ne!(dyn_out, miss_out);

    let drained = vm.drain_requested_modules();
    assert_eq!(drained, vec!["https://app.test/app/sub/missing.js".to_string()]);
    assert!(vm.drain_requested_modules().is_empty());

    let before_drain = eval_str(
        &mut vm,
        r#"
        globalThis.__pageRel = "unset";
        import("../shared.js").then((m) => { globalThis.__pageRel = String(m.sharedVal); });
        globalThis.__pageRel
        "#,
    );
    let page_rel = eval_str(&mut vm, "globalThis.__pageRel");
    assert_eq!(before_drain, "unset");
    assert_eq!(page_rel, "77");
    assert_ne!(before_drain, page_rel);
}

#[test]
fn law5_dynamic_import_and_eval_security_fail_closed() {
    assert_eq!(RegVm::new(JsPolicy::default()).heap_len(), 0);
    let mut vm = RegVm::new(JsPolicy {
        net: NetCapability {
            allowed_hosts: vec!["app.test".to_string()],
            ..NetCapability::default()
        },
        ..JsPolicy::default()
    });
    vm.install_web_apis();
    vm.set_page_url("https://app.test/dir/index.html");

    assert_eq!(vm.eval_ts("window.import('/a.js')"), Err(JsTrap::DynamicCodeForbidden));
    assert_eq!(vm.eval_ts("eval('1 + 1')"), Err(JsTrap::DynamicCodeForbidden));
    assert_eq!(vm.eval_ts("new Function('return 1')()"), Err(JsTrap::DynamicCodeForbidden));

    let evil_res = vm.eval_ts("try { import('https://evil.test/x.js'); 'caught' } catch (e) { 'caught' }");
    assert!(matches!(evil_res, Err(JsTrap::EgressBlocked(_))));
    let tok_res = vm.eval_ts("import('https://app.test/tok_secret.js')");
    assert!(matches!(tok_res, Err(JsTrap::EgressBlocked(_))));
    let smuggle_res = vm.eval_ts("import('./%2e%2e/x.js')");
    assert!(matches!(smuggle_res, Err(JsTrap::EgressBlocked(_))));
    let js_scheme = vm.eval_ts("import('javascript:alert(1)')");
    assert!(matches!(js_scheme, Err(JsTrap::EgressBlocked(_))));
    let underflow = vm.eval_ts("import('../../../../etc/passwd')");
    assert!(matches!(underflow, Err(JsTrap::EgressBlocked(_))));
    assert_ne!(
        vm.eval_ts("window.import('/a.js')"),
        vm.eval_ts("import('/a.js')")
    );
}

#[test]
fn law6_object_literal_dunder_proto_vs_prototype_pollution_guard() {
    assert_eq!(RegVm::new(JsPolicy::default()).heap_len(), 0);
    let mut vm = new_browser_vm();
    let res = eval_str(
        &mut vm,
        r#"
        const nullProto = Object.freeze({ __proto__: null, a: 1, b: 2 });
        const hasToStrNull = "toString" in nullProto;
        const protoOfNull = Object.getPrototypeOf(nullProto) === null;
        const customProto = { inherited: 42 };
        const child = { __proto__: customProto, own: 9 };
        const primProto = { __proto__: 123, ok: 1 };
        const dynKey = "dk";
        const dynNull = { [dynKey]: 55, __proto__: null };
        let cycErr = false;
        try {
            const c1 = {};
            const c2 = { __proto__: c1 };
            Object.setPrototypeOf(c1, c2);
        } catch (e) {
            cycErr = String(e).indexOf("Cyclic __proto__") >= 0;
        }
        [
            protoOfNull,
            hasToStrNull,
            nullProto.a,
            child.inherited,
            child.own,
            Object.getPrototypeOf(primProto) === Object.prototype,
            Object.getPrototypeOf(dynNull) === null,
            dynNull.dk,
            cycErr,
        ].join("|")
        "#,
    );
    assert_eq!(res, "true|false|1|42|9|true|true|55|true");

    assert_eq!(
        vm.eval_ts("const o = {}; o.__proto__ = { pwn: 1 };"),
        Err(JsTrap::PrototypePollutionBlocked)
    );
    assert_eq!(
        vm.eval_ts("const __proto__ = 88; const s = { __proto__ };"),
        Err(JsTrap::PrototypePollutionBlocked)
    );
    assert_eq!(
        vm.eval_ts("const x = { __proto__: Function.prototype };"),
        Err(JsTrap::PrototypePollutionBlocked)
    );
    assert_eq!(
        vm.eval_ts("Function.prototype.pwn = 1;"),
        Err(JsTrap::PrototypePollutionBlocked)
    );
    let ok_val = vm.eval_ts("({ __proto__: null, v: 7 }).v").expect("null proto ok");
    let blocked = vm.eval_ts("({ __proto__: Object.prototype, v: 7 })");
    assert_ne!(Ok(ok_val), blocked);

    let ts_extends = eval_str(
        &mut vm,
        r#"
        const protoArr = [11, 22];
        const tsObj = { __proto__: protoArr };
        const chained = { __proto__: tsObj };
        const plainObj = { __proto__: {} };
        [
            ({ __proto__: [] }) instanceof Array,
            ({ __proto__: [] }) instanceof Object,
            ({ __proto__: {} }) instanceof Array,
            chained instanceof Array,
            chained instanceof Object,
            Object.getPrototypeOf(tsObj) === protoArr,
            Array.isArray(tsObj),
            plainObj instanceof Object,
        ].join("|")
        "#,
    );
    assert_eq!(ts_extends, "true|true|false|true|true|true|false|true");
    assert_eq!(
        vm.eval_ts("const o = {}; o.__proto__ = [];"),
        Err(JsTrap::PrototypePollutionBlocked)
    );
    assert_ne!(
        vm.eval_ts("({ __proto__: [] }) instanceof Array"),
        vm.eval_ts("({ __proto__: {} }) instanceof Array")
    );
}

#[test]
fn law7_date_setters_utc_local_timeclip_and_annex_b_escape_unescape() {
    assert_eq!(RegVm::new(JsPolicy::default()).heap_len(), 0);
    let script = r#"
        const d = new Date(0);
        d.setUTCFullYear(2025, 1, 15);
        d.setUTCHours(13, 14, 15, 250);
        const iso1 = d.toISOString();
        d.setUTCSeconds(59, 999);
        d.setUTCMinutes(0);
        d.setUTCDate(1);
        d.setUTCMonth(0);
        d.setUTCMilliseconds(7);
        const iso2 = d.toISOString();
        d.setFullYear(50, 0, 2);
        const yr50 = d.getFullYear();
        const nanDate = new Date(NaN);
        nanDate.setFullYear(2024);
        const nanFixed = nanDate.getFullYear();
        const legacy = new Date(0);
        legacy.setYear(98);
        const yr98 = legacy.getFullYear();
        const over = new Date(0).setTime(9e15);
        const e1 = escape("Hello World!@*_+-./\u0100");
        const u1 = unescape(e1);
        const uMalformed = unescape("%ZZ%u12%20ok%");
        [
            iso1,
            iso2,
            yr50,
            nanFixed,
            yr98,
            Number.isNaN(over),
            e1,
            u1,
            uMalformed,
        ].join("|")
    "#;
    let mut bare_vm = RegVm::new(JsPolicy::default());
    let bare_out = eval_str(&mut bare_vm, script);
    let mut web_vm = new_browser_vm();
    let web_out = eval_str(&mut web_vm, script);
    let expected = concat!(
        "2025-02-15T13:14:15.250Z|",
        "2025-01-01T13:00:59.007Z|",
        "50|2024|1998|true|",
        "Hello%20World%21@*_+-./%u0100|",
        "Hello World!@*_+-./\u{0100}|",
        "%ZZ%u12 ok%"
    );
    assert_eq!(bare_out, expected);
    assert_eq!(web_out, expected);

    let esc_w = web_vm.eval_ts("escape('%20')").expect("escape");
    let raw_w = web_vm.eval_ts("unescape('%20')").expect("unescape");
    assert_ne!(web_vm.word_to_jsval(esc_w), web_vm.word_to_jsval(raw_w));
    assert_ne!(JsVal::Str(bare_out), JsVal::Bool(false));
}

fn count_op(ops: &[Inst], target: RegOp) -> usize {
    let mut n = 0usize;
    let mut pc = 0usize;
    while let Some(&inst) = ops.get(pc) {
        let op = RegOp::from_u8(inst.op_u8());
        if op == Some(target) {
            n = n.saturating_add(1);
        }
        pc = pc.saturating_add(if op.is_some_and(RegOp::is_wide_op) { 2 } else { 1 });
    }
    n
}

#[test]
fn law8_reg_opt_bytecode_gvn_move_vs_eff_globals_counterfactual() {
    assert_eq!(RegVm::new(JsPolicy::default()).heap_len(), 0);
    let mut vm = RegVm::new(JsPolicy::default());
    vm.eval_ts("var gSeed = 17;").expect("init gSeed");
    let pure_res = vm
        .eval_ts(
            r#"
            function pureFold(a) {
                const eq = (a === 1) === (a === 1);
                return (gSeed + gSeed) + (123 + 123) + (eq ? 1 : 0);
            }
            pureFold(1)
            "#,
        )
        .expect("pureFold");
    let pure_ops = vm
        .protos
        .iter()
        .rev()
        .find(|p| p.code.param_count == 1)
        .expect("pureFold proto")
        .code
        .ops
        .clone();

    let mut vm_bar = RegVm::new(JsPolicy::default());
    vm_bar.eval_ts("var gSeed = 17;").expect("init bar gSeed");
    let bar_res = vm_bar
        .eval_ts(
            r#"
            function barrierNoFold(a) {
                const x1 = gSeed;
                gSeed = 29;
                const x2 = gSeed;
                return (x1 + x2) + (123 + 123) + ((a === 1) ? 1 : 0);
            }
            barrierNoFold(1)
            "#,
        )
        .expect("barrierNoFold");
    let bar_ops = vm_bar
        .protos
        .iter()
        .rev()
        .find(|p| p.code.param_count == 1)
        .expect("barrierNoFold proto")
        .code
        .ops
        .clone();

    assert_eq!(vm.format_word(pure_res), "281");
    assert_eq!(vm_bar.format_word(bar_res), "293");
    assert_ne!(pure_res, bar_res);
    assert_eq!(count_op(&pure_ops, RegOp::LoadGlobal), 1);
    assert_eq!(count_op(&bar_ops, RegOp::LoadGlobal), 2);
    assert!(count_op(&pure_ops, RegOp::Move) >= 1);
}
