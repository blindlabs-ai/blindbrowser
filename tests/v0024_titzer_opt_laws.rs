//! Counterfactual compiler optimization, copy-forwarding, primitive folding,
//! fine-grained closure capture, TryRange sidetable, and static block laws for v0.0.2.4.

#![forbid(unsafe_code)]

use blindbrowser::{
    compiler::reg_opt::build_try_sidetable,
    reg_bytecode::{Inst, RegOp},
    JsPolicy, RegVm,
};

fn count_op(ops: &[Inst], target: RegOp) -> usize {
    ops.iter().filter(|i| i.op_u8() == target as u8).count()
}

fn eval_str(vm: &mut RegVm, src: &str) -> String {
    let w = vm.eval_ts(src).expect("eval_ts");
    vm.format_word(w)
}

#[test]
fn law1_direct_copy_forwarding_eliminates_redundant_register_reads() {
    assert_eq!(RegVm::new(JsPolicy::default()).heap_len(), 0);
    let mut vm = RegVm::new(JsPolicy::default());
    let out = eval_str(
        &mut vm,
        r#"
        function forwardChain(x) {
            const y = x;
            const z = y;
            return (z & 7) + (z | 8);
        }
        function reassignedAlias(a) {
            let x = a;
            const y = x;
            x = 99;
            return y + x;
        }
        [forwardChain(3), forwardChain(4), reassignedAlias(1), reassignedAlias(2)].join("|")
        "#,
    );
    assert_eq!(out, "14|16|100|101");

    let ops = vm
        .protos
        .iter()
        .find(|p| p.code.param_count == 1 && count_op(&p.code.ops, RegOp::BitAnd) >= 1)
        .expect("forwardChain proto")
        .code
        .ops
        .clone();
    let and_inst = ops
        .iter()
        .copied()
        .find(|i| i.op_u8() == RegOp::BitAnd as u8)
        .expect("BitAnd");
    let or_inst = ops
        .iter()
        .copied()
        .find(|i| i.op_u8() == RegOp::BitOr as u8)
        .expect("BitOr");
    let first_move = ops
        .iter()
        .copied()
        .find(|i| i.op_u8() == RegOp::Move as u8)
        .expect("Move");
    assert_ne!(first_move.a(), first_move.b());
    assert_eq!(and_inst.b(), first_move.b());
    assert_eq!(or_inst.b(), first_move.b());
    assert_ne!(and_inst.b(), first_move.a());
}

#[test]
fn law2_primitive_int_fold_gvn_asymmetry_and_hostile_valueof() {
    assert_eq!(RegVm::new(JsPolicy::default()).heap_len(), 0);
    let mut vm = RegVm::new(JsPolicy::default());
    vm.eval_ts("var gSeed = 11;").expect("init gSeed");
    let pure_res = eval_str(
        &mut vm,
        r#"
        function primAsym(x) {
            const a = 12;
            const b = 30;
            const g1 = gSeed;
            const sum1 = a + b;
            const sum2 = a + b;
            const bits = (sum1 ^ 7) & 15;
            const g2 = gSeed;
            return g1 + g2 + sum1 + sum2 + bits + x;
        }
        primAsym(1)
        "#,
    );
    assert_eq!(pure_res, "120");
    let prim_ops = vm
        .protos
        .iter()
        .rev()
        .find(|p| p.code.param_count == 1)
        .expect("primAsym proto")
        .code
        .ops
        .clone();
    assert_eq!(count_op(&prim_ops, RegOp::LoadGlobal), 1);
    assert_eq!(count_op(&prim_ops, RegOp::BitXor), 0);
    assert_eq!(count_op(&prim_ops, RegOp::BitAnd), 0);
    assert!(
        prim_ops.iter().any(|i| i.op_u8() == RegOp::LoadInt as u8 && i.sbx() == 42),
        "expected folded LoadInt 42"
    );
    assert!(
        prim_ops.iter().any(|i| i.op_u8() == RegOp::LoadInt as u8 && i.sbx() == 13),
        "expected folded LoadInt 13"
    );

    let neg_zero = eval_str(&mut vm, "[Object.is(0 * -1, -0), Object.is(-(0), -0), Object.is(0 * 1, -0)].join('|')");
    assert_eq!(neg_zero, "true|true|false");

    let hostile = eval_str(
        &mut vm,
        r#"
        let n = 0;
        const o = { valueOf() { return ++n; } };
        const total = (o | 0) + (o | 0);
        total + "|" + n
        "#,
    );
    let benign = eval_str(
        &mut vm,
        r#"
        let m = 0;
        const q = { valueOf() { return ++m; } };
        const total = (q | 0) + (1 | 0);
        total + "|" + m
        "#,
    );
    assert_eq!(hostile, "3|2");
    assert_eq!(benign, "2|1");
    assert_ne!(hostile, benign);
}

#[test]
fn law3_fine_grained_closure_capture_preserves_mutation_and_folds_uncaptured() {
    assert_eq!(RegVm::new(JsPolicy::default()).heap_len(), 0);
    let mut vm = RegVm::new(JsPolicy::default());
    let mut_res = eval_str(
        &mut vm,
        r#"
        function captureAndUncap(a, b) {
            let cap = a;
            const uncap = b;
            const bump = () => { cap += 5; return cap; };
            const u1 = (uncap === 7);
            const c1 = (cap === 10);
            bump();
            const u2 = (uncap === 7);
            const c2 = (cap === 10);
            return [u1, u2, c1, c2, cap].join("|");
        }
        captureAndUncap(10, 7)
        "#,
    );
    assert_eq!(mut_res, "true|true|true|false|15");

    let split_ops = vm
        .protos
        .iter()
        .rev()
        .find(|p| p.code.param_count == 2 && count_op(&p.code.ops, RegOp::MakeClosure) >= 1)
        .expect("captureAndUncap proto")
        .code
        .ops
        .clone();
    assert_eq!(count_op(&split_ops, RegOp::StrictEq), 3);

    let mut vm_both = RegVm::new(JsPolicy::default());
    let both_res = eval_str(
        &mut vm_both,
        r#"
        function bothCaptured(a, b) {
            let cap = a;
            let cap2 = b;
            const bump = () => { cap += 5; cap2 += 0; return cap; };
            const u1 = (cap2 === 7);
            const c1 = (cap === 10);
            bump();
            const u2 = (cap2 === 7);
            const c2 = (cap === 10);
            return [u1, u2, c1, c2, cap].join("|");
        }
        bothCaptured(10, 7)
        "#,
    );
    assert_eq!(both_res, "true|true|true|false|15");
    let both_ops = vm_both
        .protos
        .iter()
        .rev()
        .find(|p| p.code.param_count == 2 && count_op(&p.code.ops, RegOp::MakeClosure) >= 1)
        .expect("bothCaptured proto")
        .code
        .ops
        .clone();
    assert_eq!(count_op(&both_ops, RegOp::StrictEq), 4);
    assert_ne!(count_op(&split_ops, RegOp::StrictEq), count_op(&both_ops, RegOp::StrictEq));
}

#[test]
fn law4_build_try_sidetable_nested_try_catch_finally_sorted_ranges() {
    assert_eq!(RegVm::new(JsPolicy::default()).heap_len(), 0);
    let nested_ops = vec![
        Inst::asbx(RegOp::TryPush, 0, 7),
        Inst::asbx(RegOp::TryPush, 0, 3),
        Inst::asbx(RegOp::LoadInt, 1, 1),
        Inst::abc(RegOp::TryPop, 0, 0, 0),
        Inst::asbx(RegOp::Jump, 0, 1),
        Inst::abc(RegOp::LoadExc, 2, 0, 0),
        Inst::abc(RegOp::TryPop, 0, 0, 0),
        Inst::asbx(RegOp::Jump, 0, 1),
        Inst::abc(RegOp::LoadExc, 3, 0, 0),
        Inst::abc(RegOp::Return, 1, 0, 0),
    ];
    let ranges = build_try_sidetable(&nested_ops);
    assert_eq!(ranges, vec![(1, 6, 8), (2, 3, 5)]);
    assert!(ranges.windows(2).all(|w| w[0] <= w[1]));

    let mut flat_ops = nested_ops.clone();
    flat_ops[0] = Inst::abc(RegOp::Move, 0, 0, 0);
    flat_ops[1] = Inst::abc(RegOp::Move, 0, 0, 0);
    let empty_ranges = build_try_sidetable(&flat_ops);
    assert!(empty_ranges.is_empty());
    assert_ne!(ranges, empty_ranges);

    let mut vm = RegVm::new(JsPolicy::default());
    let eval_try = eval_str(
        &mut vm,
        r#"
        function nestedTry() {
            let trace = "";
            try {
                try {
                    throw new Error("boom");
                } catch (e) {
                    trace += "inner:" + e.message;
                    throw e;
                } finally {
                    trace += "|finally1";
                }
            } catch (outer) {
                trace += "|outer:" + outer.message;
            } finally {
                trace += "|finally2";
            }
            return trace;
        }
        nestedTry()
        "#,
    );
    assert_eq!(eval_try, "inner:boom|finally1|outer:boom|finally2");
    let try_proto = vm
        .protos
        .iter()
        .rev()
        .find(|p| p.code.ops.iter().any(|i| i.op_u8() == RegOp::TryPush as u8))
        .expect("nestedTry proto");
    let compiled_ranges = build_try_sidetable(&try_proto.code.ops);
    assert!(compiled_ranges.len() >= 2);
    assert!(compiled_ranges.windows(2).all(|w| w[0] <= w[1]));
}

#[test]
fn law5_es2022_class_static_block_executes_at_class_definition_time() {
    assert_eq!(RegVm::new(JsPolicy::default()).heap_len(), 0);
    let mut vm = RegVm::new(JsPolicy::default());
    let with_static = eval_str(
        &mut vm,
        r#"
        let log = [];
        let captured = 0;
        class Config {
            static seed = 10;
            static {
                const doubled = this.seed * 2;
                this.ready = doubled + 1;
                captured = this.ready;
                log.push("b1:" + this.ready);
            }
            static finalVal = this.ready + 5;
            static {
                log.push("b2:" + this.finalVal);
            }
        }
        [Config.seed, Config.ready, Config.finalVal, captured, log.join(",")].join("|")
        "#,
    );
    assert_eq!(with_static, "10|21|26|21|b1:21,b2:26");

    let without_static = eval_str(
        &mut vm,
        r#"
        let cap2 = 0;
        class Plain {
            static seed = 10;
        }
        [Plain.seed, String(Plain.ready), cap2].join("|")
        "#,
    );
    assert_eq!(without_static, "10|undefined|0");
    assert_ne!(with_static, without_static);
}

#[test]
fn law6_lexical_forward_capture_live_bindings_and_block_shadowing() {
    assert_eq!(RegVm::new(JsPolicy::default()).heap_len(), 0);
    let mut vm = RegVm::new(JsPolicy::default());
    let live_res = eval_str(
        &mut vm,
        r#"
        const modLet = (e) => {
            Object.defineProperty(e, "A", { enumerable: true, get: () => eW });
            let eW = { initialize() { return 42; } };
        };
        const modConst = (e) => {
            Object.defineProperty(e, "B", { enumerable: true, get: function () { return cW; } });
            Object.defineProperty(e, "C", { enumerable: true, get: () => nestedFn() });
            function nestedFn() { return cW.val() + 1; }
            const cW = { val() { return 41; } };
        };
        const modBlock = (e) => {
            let eW = { initialize() { return -1; } };
            if (true) {
                Object.defineProperty(e, "D", { enumerable: true, get: () => eW });
                let eW = { initialize() { return 42; } };
            }
            return eW.initialize();
        };
        const modSwitch = (e, k) => {
            switch (k) {
                case 1:
                    Object.defineProperty(e, "S", { enumerable: true, get: () => swVal });
                    break;
                case 2:
                    break;
            }
            let swVal = 42;
        };
        const rLet = {};
        const rConst = {};
        const rBlock = {};
        const rSwitch = {};
        modLet(rLet);
        modConst(rConst);
        const outerRet = modBlock(rBlock);
        modSwitch(rSwitch, 1);
        [
            typeof rLet.A,
            rLet.A.initialize(),
            typeof rConst.B,
            rConst.B.val() + 1,
            rConst.C,
            rBlock.D.initialize(),
            outerRet,
            rSwitch.S,
        ].join("|")
        "#,
    );
    assert_eq!(live_res, "object|42|object|42|42|42|-1|42");
    assert_ne!(live_res, "undefined|undefined|undefined|undefined|undefined|undefined|-1|undefined");

    let shadow_and_for = eval_str(
        &mut vm,
        r#"
        function runShadow(x) {
            let i = 99;
            let eW = "outer";
            const fns = [];
            for (let i = 0; i < 3; i++) {
                fns.push(() => i);
            }
            const mid = (e) => {
                Object.defineProperty(e, "M", { enumerable: true, get: () => eW });
                let eW = "inner:" + x;
            };
            const box = {};
            mid(box);
            let swOut = "";
            {
                const getSw = () => eW;
                let eW = "block:" + x;
                swOut = getSw();
            }
            return [fns.map((f) => f()).join(","), i, box.M, swOut, eW].join("|");
        }
        runShadow(7)
        "#,
    );
    assert_eq!(shadow_and_for, "0,1,2|99|inner:7|block:7|outer");
    assert_ne!(shadow_and_for, "3,3,3|3|outer|outer|outer");
}
