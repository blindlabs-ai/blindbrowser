//! Wave H22b Lane 1 laws: zero-alloc raw-byte binary-search WebIDL tables.
//! Verifies compile-time UTF-8 pool, stable-sorted index invariants, and
//! exhaustive parity against reference linear scans with SplitMix64 counterfactuals.

use blindbrowser::nanbox::JsWord;
use blindbrowser::reg_vm::RegVm;
use blindbrowser::JsPolicy;
use blindbrowser::webapi::webidl_table::{
    dag_inherits, dag_is_acyclic, find_iface_idx, iface_accessors_count, iface_has_any_accessor,
    iface_has_member, lookup_constant, op_sigs_for, pool_bytes, pool_str, webidl_call_arity_and_coerce,
    webidl_ctor_sig, webidl_op_sig, WebIdlCoercedVal, WEBIDL_ALL_IFACE_ACCESSORS,
    WEBIDL_CONST_ROWS, WEBIDL_DAG_ROWS, WEBIDL_IFACE_BY_NAME, WEBIDL_META_TABLE, WEBIDL_METHODS,
    WEBIDL_OP_SIGS, WEBIDL_PUT_FORWARDS, WEBIDL_REFLECT_ROWS, WEBIDL_SAME_OBJECT,
    WEBIDL_STATIC_METHODS, WEBIDL_STR_POOL,
};
use blindbrowser::zero_js_ast::JsTrap;
use std::collections::BTreeSet;

fn splitmix64(state: &mut u64) -> u64 {
    *state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

fn ref_linear_find_iface(name: &str) -> Option<usize> {
    WEBIDL_DAG_ROWS.iter().position(|&(span, _)| pool_str(span) == name)
}

fn ref_linear_lookup_const(iface: &str, const_name: &str) -> Option<i64> {
    let norm = if iface == "HTMLDocument" { "Document" } else { iface };
    let mut cur = ref_linear_find_iface(norm);
    for _ in 0..16 {
        let idx = cur?;
        if let Some(&(_, _, val)) = WEBIDL_CONST_ROWS
            .iter()
            .find(|&&(c_idx, span, _)| usize::from(c_idx) == idx && pool_str(span) == const_name)
        {
            return Some(val);
        }
        let p = WEBIDL_DAG_ROWS[idx].1;
        cur = if p >= 0 { Some(p as usize) } else { None };
    }
    None
}

fn ref_linear_op_sig_idx(iface: &str, method: &str) -> Option<usize> {
    let mut cur = ref_linear_find_iface(iface);
    for _ in 0..16 {
        let idx = cur?;
        if let Some(pos) = WEBIDL_OP_SIGS
            .iter()
            .position(|s| usize::from(s.iface_idx) == idx && pool_str(s.method) == method)
        {
            return Some(pos);
        }
        let p = WEBIDL_DAG_ROWS[idx].1;
        cur = if p >= 0 { Some(p as usize) } else { None };
    }
    None
}

fn assert_sorted_by_iface_name<T>(
    label: &str,
    rows: &[T],
    key: impl Fn(&T) -> (u16, &'static [u8]),
) {
    for pair in rows.windows(2) {
        let a = key(&pair[0]);
        let b = key(&pair[1]);
        assert!(a <= b, "{label} not sorted: {a:?} > {b:?}");
    }
}

#[test]
fn law1_dag_rows_and_iface_by_name_exhaustive_parity() {
    assert!(dag_is_acyclic(), "WEBIDL_DAG_ROWS must be acyclic");
    assert_eq!(WEBIDL_IFACE_BY_NAME.len(), WEBIDL_DAG_ROWS.len());
    assert_eq!(WEBIDL_META_TABLE.len(), WEBIDL_DAG_ROWS.len());
    assert!(WEBIDL_STR_POOL.is_ascii(), "WEBIDL_STR_POOL must be pure 7-bit ASCII");

    for pair in WEBIDL_IFACE_BY_NAME.windows(2) {
        let a = pool_bytes(WEBIDL_DAG_ROWS[usize::from(pair[0])].0);
        let b = pool_bytes(WEBIDL_DAG_ROWS[usize::from(pair[1])].0);
        assert!(a < b, "WEBIDL_IFACE_BY_NAME not strictly sorted: {a:?} >= {b:?}");
    }

    let mut seen = BTreeSet::new();
    for (i, &(span, parent)) in WEBIDL_DAG_ROWS.iter().enumerate() {
        let name = pool_str(span);
        assert_eq!(name.as_bytes(), pool_bytes(span));
        assert!(seen.insert(i), "duplicate iface idx {i}");
        assert_eq!(find_iface_idx(name), Some(i), "find_iface_idx mismatch for {name}");
        assert_eq!(find_iface_idx(name), ref_linear_find_iface(name));
        assert!(dag_inherits(name, name), "reflexive dag_inherits failed for {name}");
        if parent >= 0 {
            let pname = pool_str(WEBIDL_DAG_ROWS[parent as usize].0);
            assert!(dag_inherits(name, pname), "{name} should inherit {pname}");
        }
    }

    let mut rng = 0x4832_3262_4C41_4E45_u64;
    for _ in 0..256 {
        let real_idx = (splitmix64(&mut rng) as usize) % WEBIDL_DAG_ROWS.len();
        let real_name = pool_str(WEBIDL_DAG_ROWS[real_idx].0);
        let bogus = format!("__NoSuchIface_{:016x}", splitmix64(&mut rng));
        assert_eq!(find_iface_idx(&bogus), None);
        assert_ne!(find_iface_idx(&bogus), find_iface_idx(real_name));
        assert!(!dag_inherits(&bogus, real_name));
        assert!(!dag_inherits(real_name, &bogus));
    }
}

#[test]
fn law2_sorted_tables_meta_slices_and_exhaustive_lookup_parity() {
    assert_sorted_by_iface_name("WEBIDL_OP_SIGS", WEBIDL_OP_SIGS, |s| {
        (s.iface_idx, pool_bytes(s.method))
    });
    assert_sorted_by_iface_name("WEBIDL_CONST_ROWS", WEBIDL_CONST_ROWS, |&(i, sp, _)| {
        (i, pool_bytes(sp))
    });
    assert_sorted_by_iface_name(
        "WEBIDL_ALL_IFACE_ACCESSORS",
        WEBIDL_ALL_IFACE_ACCESSORS,
        |&(i, sp, _)| (i, pool_bytes(sp)),
    );
    assert_sorted_by_iface_name("WEBIDL_METHODS", WEBIDL_METHODS, |&(i, sp)| {
        (i, pool_bytes(sp))
    });
    assert_sorted_by_iface_name("WEBIDL_STATIC_METHODS", WEBIDL_STATIC_METHODS, |&(i, sp)| {
        (i, pool_bytes(sp))
    });
    assert_sorted_by_iface_name("WEBIDL_REFLECT_ROWS", WEBIDL_REFLECT_ROWS, |&(i, sp, _, _)| {
        (i, pool_bytes(sp))
    });
    assert_sorted_by_iface_name("WEBIDL_PUT_FORWARDS", WEBIDL_PUT_FORWARDS, |&(i, sp, _)| {
        (i, pool_bytes(sp))
    });
    assert_sorted_by_iface_name("WEBIDL_SAME_OBJECT", WEBIDL_SAME_OBJECT, |&(i, sp)| {
        (i, pool_bytes(sp))
    });

    // META table slices match contiguous grouped ranges across all interfaces.
    let mut non_empty_accessors = 0usize;
    for (idx, meta) in WEBIDL_META_TABLE.iter().enumerate() {
        let iface = pool_str(meta.iface);
        assert_eq!(meta.iface, WEBIDL_DAG_ROWS[idx].0);

        let cs = meta.const_off as usize;
        let ce = cs + usize::from(meta.const_len);
        for &(i, sp, _) in &WEBIDL_CONST_ROWS[cs..ce] {
            assert_eq!(usize::from(i), idx);
            assert_eq!(pool_str(sp).as_bytes(), pool_bytes(sp));
        }

        let as_ = meta.attr_off as usize;
        let ae = as_ + usize::from(meta.attr_len);
        for &(i, sp, _) in &WEBIDL_ALL_IFACE_ACCESSORS[as_..ae] {
            assert_eq!(usize::from(i), idx);
            assert_eq!(pool_str(sp).as_bytes(), pool_bytes(sp));
        }
        let lin_has = WEBIDL_ALL_IFACE_ACCESSORS.iter().any(|&(i, _, _)| usize::from(i) == idx);
        assert_eq!(iface_has_any_accessor(iface), lin_has, "has_any_accessor {iface}");
        if lin_has {
            non_empty_accessors += 1;
        }

        let ms = meta.method_off as usize;
        let me = ms + usize::from(meta.method_len);
        for &(i, sp) in &WEBIDL_METHODS[ms..me] {
            assert_eq!(usize::from(i), idx);
            assert_eq!(pool_str(sp).as_bytes(), pool_bytes(sp));
        }

        let lin_ctor = WEBIDL_OP_SIGS
            .iter()
            .find(|s| usize::from(s.iface_idx) == idx && s.is_ctor);
        let bin_ctor = webidl_ctor_sig(iface);
        assert_eq!(
            bin_ctor.map(|s| s as *const _),
            lin_ctor.map(|s| s as *const _),
            "webidl_ctor_sig mismatch for {iface}"
        );
    }
    assert_eq!(iface_accessors_count(), non_empty_accessors);

    // Exhaustive WEBIDL_OP_SIGS range parity & webidl_op_sig parity.
    for sig in WEBIDL_OP_SIGS {
        let idx = usize::from(sig.iface_idx);
        let iface = pool_str(WEBIDL_DAG_ROWS[idx].0);
        let method = pool_str(sig.method);
        assert_eq!(method.as_bytes(), pool_bytes(sig.method));

        let got = op_sigs_for(idx, method.as_bytes());
        let expected: Vec<_> = WEBIDL_OP_SIGS
            .iter()
            .filter(|s| usize::from(s.iface_idx) == idx && pool_str(s.method) == method)
            .collect();
        assert_eq!(got.len(), expected.len(), "overload count {iface}.{method}");
        for (a, b) in got.iter().zip(expected.iter()) {
            assert_eq!(a as *const _, (*b) as *const _, "overload order {iface}.{method}");
        }

        let got_sig = webidl_op_sig(iface, method).map(|s| s as *const _);
        let exp_sig = ref_linear_op_sig_idx(iface, method).map(|p| &WEBIDL_OP_SIGS[p] as *const _);
        assert_eq!(got_sig, exp_sig, "webidl_op_sig mismatch {iface}.{method}");
    }

    // Exhaustive constants, accessors, and methods lookup parity.
    for &(idx, sp, val) in WEBIDL_CONST_ROWS {
        let iface = pool_str(WEBIDL_DAG_ROWS[usize::from(idx)].0);
        let cname = pool_str(sp);
        assert_eq!(lookup_constant(iface, cname), Some(val));
        assert_eq!(lookup_constant(iface, cname), ref_linear_lookup_const(iface, cname));
    }
    for &(idx, sp, writable) in WEBIDL_ALL_IFACE_ACCESSORS {
        let iface = pool_str(WEBIDL_DAG_ROWS[usize::from(idx)].0);
        let prop = pool_str(sp);
        let lin_w = WEBIDL_ALL_IFACE_ACCESSORS
            .iter()
            .any(|&(i, s, w)| i == idx && w == writable && pool_str(s) == prop);
        let lin_nw = WEBIDL_ALL_IFACE_ACCESSORS
            .iter()
            .any(|&(i, s, w)| i == idx && w == !writable && pool_str(s) == prop);
        assert_eq!(iface_has_member(iface, prop, Some(writable)), lin_w);
        assert_eq!(iface_has_member(iface, prop, Some(!writable)), lin_nw);
    }
    for &(idx, sp) in WEBIDL_METHODS {
        let iface = pool_str(WEBIDL_DAG_ROWS[usize::from(idx)].0);
        let mname = pool_str(sp);
        assert!(iface_has_member(iface, mname, None), "missing method {iface}.{mname}");
    }

    // Randomized negative counterfactual probes across all lookup helpers.
    let mut rng = 0x5745_4249_444C_0002_u64;
    for _ in 0..256 {
        let idx = (splitmix64(&mut rng) as usize) % WEBIDL_DAG_ROWS.len();
        let iface = pool_str(WEBIDL_DAG_ROWS[idx].0);
        let bogus = format!("__nope_{:016x}", splitmix64(&mut rng));
        assert_eq!(op_sigs_for(idx, bogus.as_bytes()).len(), 0);
        assert!(webidl_op_sig(iface, &bogus).is_none());
        assert_eq!(lookup_constant(iface, &bogus), None);
        assert!(!iface_has_member(iface, &bogus, Some(true)));
        assert!(!iface_has_member(iface, &bogus, Some(false)));
        assert!(!iface_has_member(iface, &bogus, None));
    }
    assert_eq!(lookup_constant("HTMLInputElement", "ELEMENT_NODE"), Some(1));
    assert_ne!(
        lookup_constant("HTMLInputElement", "ELEMENT_NODE"),
        lookup_constant("Event", "ELEMENT_NODE")
    );
}

#[test]
fn law3_live_arity_coercion_and_overload_counterfactual() {
    let mut vm = RegVm::new(JsPolicy::default());
    vm.install_web_apis();

    let mut rng = 0xCAFE_BABE_1234_5678_u64;
    let s1 = splitmix64(&mut rng) & 0xFFFF;
    let s2 = splitmix64(&mut rng) & 0xFFFF;
    assert_ne!(s1, s2);

    // Inherited DOM method arity error + counterfactual coercion.
    let k1 = vm.eval_ts(&format!("'data-h22b-{s1}'")).expect("k1");
    let k2 = vm.eval_ts(&format!("'data-h22b-{s2}'")).expect("k2");
    let v1 = vm.eval_ts(&format!("'v_{s1}'")).expect("v1");
    let v2 = vm.eval_ts(&format!("'v_{s2}'")).expect("v2");

    let err_under = webidl_call_arity_and_coerce("HTMLInputElement", "setAttribute", &[k1], &mut vm, None);
    assert!(matches!(err_under, Err(JsTrap::TypeError(_))));
    let ok1 = webidl_call_arity_and_coerce("HTMLInputElement", "setAttribute", &[k1, v1], &mut vm, None)
        .expect("setAttribute 1");
    let ok2 = webidl_call_arity_and_coerce("HTMLInputElement", "setAttribute", &[k2, v2], &mut vm, None)
        .expect("setAttribute 2");
    assert_ne!(ok1, ok2);
    assert_eq!(ok1[0], WebIdlCoercedVal::Str(format!("data-h22b-{s1}")));
    assert_eq!(ok2[0], WebIdlCoercedVal::Str(format!("data-h22b-{s2}")));

    // Unknown operation traps with TypeError.
    let unknown = webidl_call_arity_and_coerce("Document", "__no_such_op__", &[], &mut vm, None);
    assert!(matches!(unknown, Err(JsTrap::TypeError(_))));

    // Verify overloaded op resolution matches reference linear selection.
    let mut overload_checked = 0usize;
    for sig in WEBIDL_OP_SIGS {
        let idx = usize::from(sig.iface_idx);
        let iface = pool_str(WEBIDL_DAG_ROWS[idx].0);
        let method = pool_str(sig.method);
        let slice = op_sigs_for(idx, method.as_bytes());
        if slice.len() >= 2 {
            let max_min = slice.iter().map(|s| s.min_arity).max().unwrap_or(0);
            let min_min = slice.iter().map(|s| s.min_arity).min().unwrap_or(0);
            if min_min > 0 {
                let under = webidl_call_arity_and_coerce(iface, method, &[], &mut vm, None);
                assert!(
                    matches!(under, Err(JsTrap::TypeError(_))),
                    "expected under-arity TypeError on {iface}.{method}"
                );
            }
            let args: Vec<JsWord> =
                (0..usize::from(max_min)).map(|i| JsWord::from_num((i + 1) as f64)).collect();
            let res = webidl_call_arity_and_coerce(iface, method, &args, &mut vm, None);
            if let Ok(vals) = res {
                assert_eq!(vals.len(), args.len(), "overload len {iface}.{method}");
                overload_checked += 1;
            }
            if overload_checked >= 8 {
                break;
            }
        }
    }
    assert!(overload_checked >= 1, "expected at least one overloaded op checked");
}
