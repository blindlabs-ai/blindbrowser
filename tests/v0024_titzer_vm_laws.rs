//! Counterfactual Titzer VM & Memory Architecture laws for v0.0.2.4:
//! REG_OP_META 96-op parity, parent-linked ShapeTable linear scaling,
//! 4-entry inline PropIc polymorphism, AllocSiteFeedback presizing,
//! Webpack 5 import.meta.url resolution, contiguous Wizard-INT value_stack
//! + GC root soundness, and zero-disabled-overhead VmProbe.

#![forbid(unsafe_code)]

use blindbrowser::{
    nanbox::{PropIc, ShapeTable},
    reg_bytecode::{OP_CAN_ALLOC, OP_IS_WIDE, REG_OP_META, RegOp},
    reg_vm::VmProbe,
    JsPolicy, RegVm,
};

fn eval_str(vm: &mut RegVm, src: &str) -> String {
    let w = vm.eval_ts(src).expect("eval_ts");
    vm.format_word(w)
}

#[test]
fn law1_reg_op_meta_96_parity() {
    assert_eq!(RegVm::new(JsPolicy::default()).heap_len(), 0);
    assert_eq!(REG_OP_META.len(), 101);

    for i in 0..101u8 {
        let meta = REG_OP_META[usize::from(i)];
        assert_eq!(meta.op, i, "REG_OP_META[{i}] op mismatch");
        let op = RegOp::from_u8(i).expect("valid opcode");
        assert_eq!(op as u8, i);
        assert_eq!(op.meta(), meta);
        assert_eq!(RegOp::meta_u8(i), Some(meta));
        assert_eq!(op.is_wide_op(), (meta.flags & OP_IS_WIDE) != 0);
    }
    assert!(RegOp::meta_u8(101).is_none());

    let pure_meta = RegOp::LoadInt.meta();
    let alloc_meta = RegOp::NewObj.meta();
    let wide_meta = RegOp::GetPropICWide.meta();
    assert_eq!(pure_meta.flags & OP_CAN_ALLOC, 0);
    assert_ne!(alloc_meta.flags & OP_CAN_ALLOC, 0);
    assert_ne!(wide_meta.flags & OP_IS_WIDE, 0);
    assert_ne!(pure_meta, alloc_meta);
}

#[test]
fn law2_parent_linked_shape_table_64_prop_linear_scaling() {
    assert_eq!(RegVm::new(JsPolicy::default()).heap_len(), 0);
    let mut vm = RegVm::new(JsPolicy::default());
    let syms: Vec<_> = (0..64)
        .map(|i| vm.syms.intern(&format!("p_{i}")))
        .collect();
    let missing = vm.syms.intern("missing_prop");

    let mut table = ShapeTable::default();
    let mut shape = table.empty_shape();
    for (idx, &sym) in syms.iter().enumerate() {
        let (next, slot) = table.transition(shape, sym, &vm.syms).expect("transition");
        assert_eq!(usize::from(slot), idx);
        shape = next;
    }

    assert_eq!(table.shape_len(shape), 64);
    assert_eq!(table.len(), 65, "64 transitions from root must allocate exactly 65 shapes");
    assert_eq!(table.prop_syms(shape), syms);

    for (idx, &sym) in syms.iter().enumerate() {
        assert_eq!(table.lookup(shape, sym), Some(idx as u16));
    }
    assert_eq!(table.lookup(shape, missing), None);
    assert_ne!(table.lookup(shape, missing), table.lookup(shape, syms[0]));

    let mut scratch = Vec::new();
    table.collect_prop_syms_into(shape, &mut scratch);
    let cap_after_first = scratch.capacity();
    table.collect_prop_syms_into(shape, &mut scratch);
    assert_eq!(scratch, syms);
    assert_eq!(scratch.capacity(), cap_after_first);

    // Repeating an existing transition reuses the existing child shape linearly.
    let (reused, slot0) = table.transition(table.empty_shape(), syms[0], &vm.syms).expect("reused");
    assert_eq!(slot0, 0);
    assert_eq!(table.len(), 65);
    assert_ne!(reused, table.empty_shape());
}

#[test]
fn law3_prop_ic_4_entry_polymorphic_hit_rate_over_95_pct() {
    assert_eq!(RegVm::new(JsPolicy::default()).heap_len(), 0);
    let mut ic = PropIc::default();
    for round in 0..250u32 {
        for shape in 1..=4u32 {
            let expected_slot = (shape * 2) as u16;
            if let Some(slot) = ic.lookup(shape) {
                assert_eq!(slot, expected_slot);
                ic.record_hit();
            } else {
                ic.insert(shape, expected_slot);
            }
        }
        let _ = round;
    }
    assert_eq!(ic.misses, 4);
    assert_eq!(ic.hits, 996);
    assert!(ic.hits * 100 / (ic.hits + ic.misses) > 95);

    // Counterfactual: 5 distinct shapes exceed the 4-entry inline capacity and evict.
    let mut ic_5 = PropIc::default();
    for _ in 0..20 {
        for shape in 1..=5u32 {
            let expected_slot = shape as u16;
            if ic_5.lookup(shape).is_some() {
                ic_5.record_hit();
            } else {
                ic_5.insert(shape, expected_slot);
            }
        }
    }
    assert_ne!(ic_5.misses, 5, "5-shape megamorphic rotation must evict beyond 4 slots");

    // Live VM polymorphic IC test across 4 object shapes.
    let mut vm = RegVm::new(JsPolicy::default());
    let out = eval_str(
        &mut vm,
        r#"
        function readX(o) { return o.x; }
        const objs = [
            { x: 1, a: 10 },
            { b: 20, x: 2 },
            { c: 30, d: 40, x: 3 },
            { e: 50, f: 60, g: 70, x: 4 }
        ];
        let sum = 0;
        for (let i = 0; i < 400; i++) {
            sum += readX(objs[i & 3]);
        }
        sum
        "#,
    );
    assert_eq!(out, "1000");
    let (hits, misses) = vm.ic_stats();
    assert!(hits > 0 && misses > 0);
    assert!(hits * 100 / (hits + misses) >= 95, "hits={hits} misses={misses}");
}

#[test]
fn law4_alloc_site_feedback_presizing() {
    assert_eq!(RegVm::new(JsPolicy::default()).heap_len(), 0);
    let mut vm = RegVm::new(JsPolicy::default());
    let res = eval_str(
        &mut vm,
        r#"
        function makePoint(x, y, z) {
            const o = {};
            o.x = x;
            o.y = y;
            o.z = z;
            return o;
        }
        let last = null;
        for (let i = 0; i < 8; i++) {
            last = makePoint(i, i + 1, i + 2);
        }
        last.x + "|" + last.y + "|" + last.z
        "#,
    );
    assert_eq!(res, "7|8|9");
    let has_presized = vm
        .alloc_feedback()
        .iter()
        .any(|fb| fb.pre_cap >= 3 && fb.terminal_shape != 0 && fb.count >= 3);
    assert!(has_presized, "expected AllocSiteFeedback pre_cap >= 3: {:?}", vm.alloc_feedback());

    let obj_w = vm.eval_ts("makePoint(10, 20, 30)").expect("makePoint");
    let oid = obj_w.as_obj_id().expect("object id");
    let obj = &vm.objects[oid as usize];
    assert_ne!(obj.alloc_site, 0);
    assert!(obj.slots.capacity() >= 3, "slots capacity={}", obj.slots.capacity());
    assert_ne!(obj.slots.capacity(), 0);
}

#[test]
fn law5_import_meta_url_module_and_script_webpack5_contract() {
    assert_eq!(RegVm::new(JsPolicy::default()).heap_len(), 0);
    let mut vm = RegVm::new(JsPolicy::default());

    let blank_url = eval_str(&mut vm, "typeof import.meta.url + '|' + import.meta.url");
    assert_eq!(blank_url, "string|about:blank");

    vm.set_page_url("https://github.com/rust-lang/rust");
    let page_url_res = eval_str(&mut vm, "typeof import.meta.url + '|' + import.meta.url");
    assert_eq!(page_url_res, "string|https://github.com/rust-lang/rust");
    assert_ne!(page_url_res, blank_url);

    let mod_url = "https://github.githubassets.com/assets/wp-runtime-demo.js";
    let mod_word = vm
        .eval_module(
            mod_url,
            r#"
            const sameRef = (import.meta === import.meta);
            let c;
            if ("string" == typeof import.meta.url) {
                c = import.meta.url;
            }
            if (!c) {
                throw new Error("Automatic publicPath is not supported in this browser");
            }
            export const out = sameRef + "|" + c;
            out
            "#,
        )
        .expect("webpack 5 import.meta.url module eval");
    let mod_out = vm.format_word(mod_word);
    assert_eq!(mod_out, format!("true|{mod_url}"));
    assert_ne!(mod_out, format!("true|{}", "https://github.com/rust-lang/rust"));
}

#[test]
fn law6_wizard_value_stack_deep_recursion_and_gc_mark_soundness() {
    assert_eq!(RegVm::new(JsPolicy::default()).heap_len(), 0);
    let policy = JsPolicy {
        max_heap_objects: 2048,
        max_call_depth: 1024,
        max_fuel: 2_000_000,
        ..JsPolicy::default()
    };
    let mut vm = RegVm::new(policy);
    let out = eval_str(
        &mut vm,
        r#"
        function makeAdder(base) {
            return (x) => base + x;
        }
        function churn(n) {
            for (let i = 0; i < 10; i++) {
                const dead = { junk: [n, i] };
                if (dead.junk[0] < 0) return -1;
            }
            return 0;
        }
        function descend(n, acc) {
            const boxObj = { step: n, val: acc };
            churn(n);
            if (n <= 0) {
                return boxObj.val;
            }
            const add1 = makeAdder(1);
            return add1(descend(n - 1, boxObj.val + 1)) - 1;
        }
        descend(180, 0)
        "#,
    );
    assert_eq!(out, "180");
    assert_eq!(vm.vsp(), 0, "value_stack pointer must unwind cleanly to 0");

    let before_gc = vm.heap_len();
    let reclaimed = vm.collect_garbage();
    let after_gc = vm.heap_len();
    assert!(reclaimed > 0, "expected dead closures/objects to be reclaimed");
    assert_ne!(before_gc, after_gc);
}

#[test]
fn law7_vm_probe_zero_overhead_toggle() {
    assert_eq!(RegVm::new(JsPolicy::default()).heap_len(), 0);
    let mut vm = RegVm::new(JsPolicy::default());
    assert!(!vm.probe_enabled);

    let _ = eval_str(
        &mut vm,
        r#"
        const obj = { a: 1 };
        let sum = 0;
        for (let i = 0; i < 100; i++) {
            sum += obj.a;
        }
        sum
        "#,
    );
    let _ = vm.collect_garbage();
    assert_eq!(vm.probe_stats(), &VmProbe::default(), "disabled probe must stay all-zero");

    vm.set_probe_enabled(true);
    let _ = eval_str(
        &mut vm,
        r#"
        const item = { v: 7 };
        let acc = 0;
        for (let i = 0; i < 64; i++) {
            acc += item.v;
        }
        acc
        "#,
    );
    let _ = vm.collect_garbage();
    let err = vm.eval_ts("throw new Error('probe fault');");
    assert!(err.is_err());

    let stats = vm.probe_stats().clone();
    assert_ne!(stats, VmProbe::default());
    assert!(stats.ops_executed > 0);
    assert!(stats.ic_hits > 0);
    assert!(stats.gc_runs >= 1);
    assert!(stats.faults >= 1);
    assert!(stats.max_vsp > 0);

    vm.reset_probe();
    assert_eq!(vm.probe_stats(), &VmProbe::default());
}

#[test]
fn law8_module_scope_capture_microtask_and_lazy_closure_base_url() {
    assert_eq!(RegVm::new(JsPolicy::default()).heap_len(), 0);
    let mut vm = RegVm::new(JsPolicy::browser_default());
    vm.install_web_apis();
    vm.set_page_url("https://site.example/index.html");

    let mod_url = "https://cdn.example/assets/app.js";
    vm.eval_module(
        mod_url,
        r#"
        class ModProbe {
            probe() {
                import("./cls.js").catch(() => {});
                return import.meta.url;
            }
        }
        globalThis.__ModClass = ModProbe;
        globalThis.__savedModFn = function() {
            const lazyInner = () => {
                import("./sub.js").catch(() => {});
                return import.meta.url;
            };
            return lazyInner();
        };
        globalThis.__modThenCb = function() {
            import("./micro.js").catch(() => {});
            return import.meta.url;
        };
        "#,
    )
    .expect("eval_module");

    // Host page import.meta.url must remain unaffected after eval_module returns.
    let page_meta = eval_str(&mut vm, "import.meta.url");
    assert_eq!(page_meta, "https://site.example/index.html");
    assert_ne!(page_meta, mod_url);

    // Saved/lazy module closure invoked via eval_ts resolves against defining module URL.
    let sync_meta = eval_str(&mut vm, "globalThis.__savedModFn()");
    assert_eq!(sync_meta, mod_url);
    assert_ne!(sync_meta, "https://site.example/index.html");
    let sync_reqs = vm.drain_requested_modules();
    assert!(
        sync_reqs.iter().any(|u| u == "https://cdn.example/assets/sub.js"),
        "expected cdn sub.js request, got {sync_reqs:?}"
    );
    assert_ne!(
        sync_reqs.as_slice(),
        &["https://site.example/sub.js".to_string()]
    );

    // Promise .then(...) microtask resolves against defining module URL while caller keeps page_url.
    let _ = eval_str(
        &mut vm,
        r#"
        globalThis.__afterThen = "unset";
        Promise.resolve()
            .then(globalThis.__modThenCb)
            .then((u) => {
                globalThis.__afterThen = u + "|" + import.meta.url;
            });
        "#,
    );
    let after_then = eval_str(&mut vm, "globalThis.__afterThen");
    assert_eq!(after_then, format!("{mod_url}|https://site.example/index.html"));
    assert_ne!(after_then, "https://site.example/index.html|https://site.example/index.html");
    let micro_reqs = vm.drain_requested_modules();
    assert!(
        micro_reqs.iter().any(|u| u == "https://cdn.example/assets/micro.js"),
        "expected cdn micro.js request, got {micro_reqs:?}"
    );
    assert_ne!(
        micro_reqs.as_slice(),
        &["https://site.example/micro.js".to_string()]
    );

    // Cloned class instance method preserves module specifier via cloned_proto_specs.
    let cls_meta = eval_str(&mut vm, "(new globalThis.__ModClass()).probe()");
    assert_eq!(cls_meta, mod_url);
    let cls_reqs = vm.drain_requested_modules();
    assert!(
        cls_reqs.iter().any(|u| u == "https://cdn.example/assets/cls.js"),
        "expected cdn cls.js request, got {cls_reqs:?}"
    );
    assert_ne!(
        cls_reqs.as_slice(),
        &["https://site.example/cls.js".to_string()]
    );
}
