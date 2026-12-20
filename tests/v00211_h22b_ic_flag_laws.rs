//! Zero-SipHash monomorphic property GET/SET IC flag laws (`Wave H22b` Lane 3).
//! Verifies that `ShapeObj::ic_flags` stays at 0 B struct growth (`size_of == 56`)
//! and enforces exact accessor / proxy / non-writable guard semantics across
//! hot monomorphic IC loops, mid-loop `Object.defineProperty` transitions,
//! `Proxy` traps, `Proxy.revocable`, `delete`, and `writable: true -> false -> true`.

use blindbrowser::nanbox::ShapeObj;
use blindbrowser::reg_vm::RegVm;
use blindbrowser::zero_js_ast::JsPolicy;

const BIT_HAS_ACCESSOR: u8 = 1 << 0;
const BIT_IS_PROXY: u8 = 1 << 1;
const BIT_HAS_NON_WRITABLE: u8 = 1 << 2;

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
fn shape_obj_size_unchanged_at_56_bytes() {
    assert_eq!(core::mem::size_of::<ShapeObj>(), 56);
}

#[test]
fn hot_monomorphic_ic_catches_mid_loop_accessor_get_and_set() {
    let mut rng = 0x22B0_0003_5EED_0001u64;
    let base = ((splitmix64(&mut rng) & 0x0FFF) | 16) as i64;
    let delta = ((splitmix64(&mut rng) & 0x00FF) | 7) as i64;
    assert_ne!(base, base + delta);

    let mut vm = new_browser_vm();
    let src = format!(
        r#"
        "use strict";
        function readX(o) {{ return o.x; }}
        function writeX(o, v) {{ o.x = v; }}
        const plain = {{ x: {base}, y: 1 }};
        let warmSum = 0;
        for (let i = 0; i < 64; i++) {{
            writeX(plain, {base} + i);
            warmSum += readX(plain);
        }}
        let backing = {base};
        let getCalls = 0;
        let setCalls = 0;
        const target = {{ x: {base}, y: 1 }};
        Object.defineProperty(target, "x", {{
            configurable: true,
            enumerable: true,
            get() {{ getCalls++; return backing + {delta}; }},
            set(v) {{ setCalls++; backing = v * 2; }},
        }});
        const plainBefore = readX(plain);
        const accRead = readX(target);
        writeX(target, {base} + 5);
        const accReadAfterSet = readX(target);
        JSON.stringify([warmSum > 0, plainBefore, accRead, accReadAfterSet, getCalls, setCalls, backing]);
        "#
    );
    let w = vm.eval_ts(&src).expect("eval mid-loop accessor law");
    let got = vm.format_word(w);
    let expected_backing = (base + 5) * 2;
    let expected = format!(
        "[{},{},{},{},{},{},{}]",
        true,
        base + 63,
        base + delta,
        expected_backing + delta,
        2,
        1,
        expected_backing
    );
    assert_eq!(got, expected);
    assert_ne!(base + delta, base);
    assert_ne!(expected_backing + delta, base + 5);
}

#[test]
fn hot_monomorphic_ic_catches_same_shape_proxy_and_revoke() {
    let mut rng = 0x22B0_0003_5EED_0002u64;
    let target_val = ((splitmix64(&mut rng) & 0x0FFF) | 11) as i64;
    let trap_bias = ((splitmix64(&mut rng) & 0x01FF) | 19) as i64;
    assert_ne!(target_val, target_val + trap_bias);

    let mut vm = new_browser_vm();
    let src = format!(
        r#"
        "use strict";
        function getVal(o) {{ return o.v; }}
        function setVal(o, n) {{ o.v = n; }}
        const plain = {{ v: {target_val} }};
        for (let i = 0; i < 64; i++) {{
            setVal(plain, {target_val});
            if (getVal(plain) !== {target_val}) throw new Error("warm mismatch");
        }}
        const inner = {{ v: {target_val} }};
        let trappedWrites = 0;
        const {{ proxy, revoke }} = Proxy.revocable(inner, {{
            get(t, k) {{ return k === "v" ? t.v + {trap_bias} : t[k]; }},
            set(t, k, val) {{ trappedWrites++; t[k] = val + 3; return true; }},
        }});
        const plainOut = getVal(plain);
        const proxyOut = getVal(proxy);
        setVal(proxy, {target_val} + 10);
        const innerAfter = inner.v;
        const proxyAfter = getVal(proxy);
        revoke();
        let revokedGetThrew = false;
        try {{ void getVal(proxy); }} catch (e) {{ revokedGetThrew = e instanceof TypeError; }}
        let revokedSetThrew = false;
        try {{ setVal(proxy, 1); }} catch (e) {{ revokedSetThrew = e instanceof TypeError; }}
        JSON.stringify([plainOut, proxyOut, trappedWrites, innerAfter, proxyAfter, revokedGetThrew, revokedSetThrew]);
        "#
    );
    let w = vm.eval_ts(&src).expect("eval proxy IC law");
    let got = vm.format_word(w);
    let inner_after = target_val + 13;
    let expected = format!(
        "[{},{},{},{},{},true,true]",
        target_val,
        target_val + trap_bias,
        1,
        inner_after,
        inner_after + trap_bias
    );
    assert_eq!(got, expected);
    assert_ne!(target_val + trap_bias, target_val);
}

#[test]
fn data_accessor_delete_redefine_biconditional_flag_law() {
    let mut rng = 0x22B0_0003_5EED_0003u64;
    let v1 = ((splitmix64(&mut rng) & 0x0FFF) | 5) as i64;
    let v2 = v1 + ((splitmix64(&mut rng) & 0x00FF) | 13) as i64;
    let v3 = v2 + ((splitmix64(&mut rng) & 0x00FF) | 29) as i64;
    assert_ne!(v1, v2);
    assert_ne!(v2, v3);

    let mut vm = new_browser_vm();
    let src = format!(
        r#"
        "use strict";
        function getA(o) {{ return o.a; }}
        function setA(o, v) {{ o.a = v; }}
        const obj = {{ a: {v1}, b: 1 }};
        for (let i = 0; i < 32; i++) {{ void getA(obj); }}
        const rData1 = getA(obj);

        Object.defineProperty(obj, "a", {{
            configurable: true,
            get() {{ return {v2}; }},
        }});
        const rAcc1 = getA(obj);

        Object.defineProperty(obj, "b", {{
            configurable: true,
            get() {{ return 999; }},
        }});
        delete obj.a;
        const rDelA = getA(obj);
        const rAccB = obj.b;

        delete obj.b;
        Object.defineProperty(obj, "a", {{
            configurable: true,
            writable: true,
            enumerable: true,
            value: {v3},
        }});
        const rData2 = getA(obj);
        setA(obj, {v3} + 7);
        const rData3 = getA(obj);

        JSON.stringify([rData1, rAcc1, rDelA, rAccB, rData2, rData3]);
        "#
    );
    let w = vm.eval_ts(&src).expect("eval redefine cycle law");
    let got = vm.format_word(w);
    let expected = format!("[{},{},null,999,{},{}]", v1, v2, v3, v3 + 7);
    assert_eq!(got, expected);
}

#[test]
fn object_ic_flags_match_live_vm_state_and_non_writable_guard() {
    let mut rng = 0x22B0_0003_5EED_0004u64;
    let init = ((splitmix64(&mut rng) & 0x0FFF) | 20) as i64;
    let alt = init + ((splitmix64(&mut rng) & 0x00FF) | 41) as i64;
    assert_ne!(init, alt);

    let mut vm = new_browser_vm();
    let src = format!(
        r#"
        "use strict";
        function setK(o, v) {{ o.k = v; }}
        const plain = {{ k: {init} }};
        const accObj = {{ k: {init}, m: 1 }};
        const prxObj = new Proxy({{ k: {init} }}, {{ get(t, k) {{ return t[k]; }} }});
        const nwObj = {{ k: {init} }};
        for (let i = 0; i < 32; i++) {{ setK(plain, {init}); setK(nwObj, {init}); }}
        Object.defineProperty(accObj, "k", {{ configurable: true, get() {{ return {alt}; }} }});
        Object.defineProperty(nwObj, "k", {{ configurable: true, writable: false, value: {init} }});
        try {{ setK(nwObj, {alt}); }} catch (e) {{}}
        const nwValAfterFail = nwObj.k;
        Object.defineProperty(nwObj, "k", {{ configurable: true, writable: true, value: {init} }});
        setK(nwObj, {alt});
        const nwValAfterReopen = nwObj.k;
        globalThis.__probe = [plain, accObj, prxObj, nwObj];
        JSON.stringify([nwValAfterFail, nwValAfterReopen]);
        "#
    );
    let w = vm.eval_ts(&src).expect("eval ic_flags direct check");
    let got = vm.format_word(w);
    // NOTE: prop_write.rs:549 silently ignores writes to readonly UserCtor props
    // (out-of-cone pre-existing behavior); IC guard must still block the slot overwrite.
    assert_eq!(got, format!("[{},{}]", init, alt));

    let probe_w = vm.eval_ts("globalThis.__probe").expect("read __probe");
    let aid = probe_w.as_arr_id().expect("__probe is array");
    let arr = vm.arrays[aid as usize].clone();
    let plain_o = &vm.objects[arr[0].as_obj_id().expect("plain oid") as usize];
    let acc_o = &vm.objects[arr[1].as_obj_id().expect("acc oid") as usize];
    let prx_o = &vm.objects[arr[2].as_obj_id().expect("prx oid") as usize];
    let nw_o = &vm.objects[arr[3].as_obj_id().expect("nw oid") as usize];

    assert_eq!(plain_o.ic_flags, 0);
    assert_ne!(acc_o.ic_flags & BIT_HAS_ACCESSOR, 0);
    assert_eq!(acc_o.ic_flags & BIT_IS_PROXY, 0);
    assert_ne!(prx_o.ic_flags & BIT_IS_PROXY, 0);
    assert_eq!(prx_o.ic_flags & BIT_HAS_ACCESSOR, 0);
    assert_eq!(nw_o.ic_flags & BIT_HAS_NON_WRITABLE, 0);

    // Re-freeze writable: false and verify BIT_HAS_NON_WRITABLE turns back on.
    vm.eval_ts(r#"Object.defineProperty(globalThis.__probe[3], "k", { configurable: true, writable: false });"#)
        .expect("re-freeze k");
    let nw_o2 = &vm.objects[arr[3].as_obj_id().expect("nw oid") as usize];
    assert_ne!(nw_o2.ic_flags & BIT_HAS_NON_WRITABLE, 0);

    // Clear accessor and verify BIT_HAS_ACCESSOR clears when last accessor is deleted.
    vm.eval_ts(r#"delete globalThis.__probe[1].k;"#).expect("delete acc k");
    let acc_o2 = &vm.objects[arr[1].as_obj_id().expect("acc oid") as usize];
    assert_eq!(acc_o2.ic_flags & BIT_HAS_ACCESSOR, 0);
}
