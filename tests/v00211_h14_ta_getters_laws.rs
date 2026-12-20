//! ECMA-262 Sec. 23.2.3 `%TypedArray%.prototype` getter accessor counterfactual laws
//! (`h14-ta-getters-he1`, Cone O1):
//! - `%TypedArray%.prototype` exposes `{ get: fn, set: undefined, enumerable: false, configurable: true }`
//!   for `byteLength`, `byteOffset`, `length`, `buffer`, and `Symbol.toStringTag`.
//! - Concrete subclass prototypes (`Uint8Array.prototype`, `Int32Array.prototype`, `Float64Array.prototype`)
//!   inherit rather than shadow those own accessor properties.
//! - Branded execution succeeds across all 11 TypedArray kinds (both `u8a_id` and `ObjId`-backed views,
//!   non-zero `byteOffset` subarrays, and `Proxy`-wrapped instances) and resists own-slot shadowing.
//! - `byteLength`/`byteOffset`/`length`/`buffer` throw catchable `TypeError` on incompatible receivers;
//!   `[Symbol.toStringTag]` returns the exact constructor name on TypedArrays and `undefined` otherwise.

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
fn typed_array_proto_getter_descriptors_and_commutator() {
    let mut vm = new_browser_vm();
    let src = r#"
        const taP = Object.getPrototypeOf(Uint8Array.prototype);
        const keys = ["byteLength", "byteOffset", "length", "buffer", Symbol.toStringTag];
        const concProtos = [
            Uint8Array.prototype,
            Int8Array.prototype,
            Int32Array.prototype,
            Float64Array.prototype,
            BigInt64Array.prototype,
        ];
        const out = [];
        for (let i = 0; i < keys.length; i++) {
            const k = keys[i];
            const d = Object.getOwnPropertyDescriptor(taP, k);
            out.push([
                typeof d.get,
                d.set === undefined,
                d.enumerable,
                d.configurable,
                "value" in d,
                "writable" in d,
                Object.hasOwn(taP, k),
                k in taP,
                Reflect.has(taP, k),
                k in Uint8Array.prototype,
                Reflect.has(Uint8Array.prototype, k),
            ].join(":"));
            for (let j = 0; j < concProtos.length; j++) {
                if (Object.getOwnPropertyDescriptor(concProtos[j], k) !== undefined) {
                    out.push("BAD_OWN_" + j + "_" + i);
                }
            }
        }
        out.join("|");
    "#;
    let w = vm.eval_ts(src).expect("descriptor check");
    let got = vm.format_word(w);
    let expected = [
        "function:true:false:true:false:false:true:true:true:true:true"; 5
    ]
    .join("|");
    assert_eq!(got, expected);
}

#[test]
fn typed_array_getters_all_11_kinds_subarrays_and_proxy_counterfactual() {
    let mut rng = 0x14A0_7A6E_77E2_0011u64;
    let len_a = ((splitmix64(&mut rng) % 5) + 2) as i64;
    let len_b = ((splitmix64(&mut rng) % 5) + 7) as i64;
    let off_a = ((splitmix64(&mut rng) % 2) + 1) as i64;
    let off_b = ((splitmix64(&mut rng) % 2) + 3) as i64;
    assert_ne!(len_a, len_b);
    assert_ne!(off_a, off_b);

    let run = |len: i64, off_elems: i64| -> String {
        let mut vm = new_browser_vm();
        let src = format!(
            r#"
            const taP = Object.getPrototypeOf(Uint8Array.prototype);
            const gBL = Object.getOwnPropertyDescriptor(taP, "byteLength").get;
            const gBO = Object.getOwnPropertyDescriptor(taP, "byteOffset").get;
            const gLN = Object.getOwnPropertyDescriptor(taP, "length").get;
            const gBF = Object.getOwnPropertyDescriptor(taP, "buffer").get;
            const gTG = Object.getOwnPropertyDescriptor(taP, Symbol.toStringTag).get;
            const ab = new ArrayBuffer(128);
            const specs = [
                ["Int8Array", Int8Array, 1],
                ["Uint8Array", Uint8Array, 1],
                ["Uint8ClampedArray", Uint8ClampedArray, 1],
                ["Int16Array", Int16Array, 2],
                ["Uint16Array", Uint16Array, 2],
                ["Int32Array", Int32Array, 4],
                ["Uint32Array", Uint32Array, 4],
                ["Float32Array", Float32Array, 4],
                ["Float64Array", Float64Array, 8],
                ["BigInt64Array", BigInt64Array, 8],
                ["BigUint64Array", BigUint64Array, 8],
            ];
            const out = [];
            for (let i = 0; i < specs.length; i++) {{
                const name = specs[i][0];
                const Ctor = specs[i][1];
                const bpe = specs[i][2];
                const offBytes = {off_elems} * bpe;
                const direct = new Ctor({len});
                const view = new Ctor(ab, offBytes, {len});
                const sub = direct.subarray(1, {len});
                const prox = new Proxy(view, {{}});
                out.push([
                    name,
                    gTG.call(direct),
                    gLN.call(direct),
                    gBL.call(direct),
                    gBO.call(direct),
                    gBF.call(direct) === direct.buffer,
                    gTG.call(view),
                    gLN.call(view),
                    gBL.call(view),
                    gBO.call(view),
                    gBF.call(view) === ab,
                    gTG.call(sub),
                    gLN.call(sub),
                    gBL.call(sub),
                    gBO.call(sub),
                    gBF.call(sub) === direct.buffer,
                    gTG.call(prox),
                    gBL.call(prox),
                    gBO.call(prox),
                    gLN.call(prox),
                    gBF.call(prox) === ab,
                ].join(":"));
            }}
            const u8Direct = new Uint8Array({len});
            const u8View = new Uint8Array(ab, {off_elems}, {len});
            u8View.byteLength = 9999;
            u8View.byteOffset = 8888;
            u8View.length = 7777;
            u8View.buffer = {{ fake: true }};
            out.push([
                "SHADOW",
                gBL.call(u8View),
                gBO.call(u8View),
                gLN.call(u8View),
                gBF.call(u8View) === ab,
                gTG.call(u8Direct),
            ].join(":"));
            out.join("|");
            "#
        );
        let w = vm.eval_ts(&src).expect("all 11 typed arrays law");
        vm.format_word(w)
    };

    let expected = |len: i64, off_elems: i64| -> String {
        let specs = [
            ("Int8Array", 1),
            ("Uint8Array", 1),
            ("Uint8ClampedArray", 1),
            ("Int16Array", 2),
            ("Uint16Array", 2),
            ("Int32Array", 4),
            ("Uint32Array", 4),
            ("Float32Array", 4),
            ("Float64Array", 8),
            ("BigInt64Array", 8),
            ("BigUint64Array", 8),
        ];
        let mut parts: Vec<String> = specs
            .iter()
            .map(|&(name, bpe)| {
                let bl = len * bpe;
                let off_b = off_elems * bpe;
                let sub_len = len - 1;
                let sub_bl = sub_len * bpe;
                format!(
                    "{name}:{name}:{len}:{bl}:0:true:{name}:{len}:{bl}:{off_b}:true:{name}:{sub_len}:{sub_bl}:{bpe}:true:{name}:{bl}:{off_b}:{len}:true"
                )
            })
            .collect();
        parts.push(format!("SHADOW:{len}:{off_elems}:{len}:true:Uint8Array"));
        parts.join("|")
    };

    let r1 = run(len_a, off_a);
    let r2 = run(len_b, off_b);
    assert_ne!(r1, r2);
    assert_eq!(r1, expected(len_a, off_a));
    assert_eq!(r2, expected(len_b, off_b));
}

#[test]
fn typed_array_getters_brand_rejection_and_tag_undefined() {
    let mut vm = new_browser_vm();
    let src = r#"
        const taP = Object.getPrototypeOf(Uint8Array.prototype);
        const gBL = Object.getOwnPropertyDescriptor(taP, "byteLength").get;
        const gBO = Object.getOwnPropertyDescriptor(taP, "byteOffset").get;
        const gLN = Object.getOwnPropertyDescriptor(taP, "length").get;
        const gBF = Object.getOwnPropertyDescriptor(taP, "buffer").get;
        const gTG = Object.getOwnPropertyDescriptor(taP, Symbol.toStringTag).get;
        const catchN = (fn) => { try { fn(); return "NO_THROW"; } catch (e) { return e.name; } };
        const ab = new ArrayBuffer(8);
        const dv = new DataView(ab);
        const bad = [
            {},
            ab,
            dv,
            [],
            null,
            undefined,
            42,
            "abc",
            true,
            Symbol("s"),
            taP,
        ];
        const out = [];
        for (let i = 0; i < bad.length; i++) {
            const r = bad[i];
            out.push([
                catchN(() => gBL.call(r)),
                catchN(() => gBO.call(r)),
                catchN(() => gLN.call(r)),
                catchN(() => gBF.call(r)),
                gTG.call(r) === undefined,
            ].join(":"));
        }
        out.join("|");
    "#;
    let w = vm.eval_ts(src).expect("brand rejection law");
    let got = vm.format_word(w);
    let expected = ["TypeError:TypeError:TypeError:TypeError:true"; 11].join("|");
    assert_eq!(got, expected);
}
