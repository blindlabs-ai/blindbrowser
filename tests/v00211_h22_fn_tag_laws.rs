//! H22 laws: ECMA-262 Sec 20.2.3.5 `Function.prototype.toString` native names
//! and Sec 25.3.4.25 / Sec 25.1.5.4 `DataView` / `ArrayBuffer` `Symbol.toStringTag`.

use blindbrowser::agent_dom::BrowserTab;
use blindbrowser::{JsPolicy, JsVal};

fn new_tab() -> BrowserTab {
    let mut tab = BrowserTab::new(1280, 720);
    let mut pol = JsPolicy::browser_default();
    pol.max_fuel = 10_000_000;
    pol.max_heap_objects = 32_768;
    tab.load_page(
        "https://example.test/",
        "<!doctype html><html><body>ok</body></html>",
        "",
        pol.clone(),
    )
    .expect("load base html");
    tab.vm_mut().policy = pol;
    tab
}

fn eval_str(tab: &mut BrowserTab, code: &str) -> String {
    match tab.eval_zerojs(code) {
        Ok(JsVal::Str(s)) => s,
        other => panic!("expected string from `{code}`, got {other:?}"),
    }
}

fn splitmix64(state: &mut u64) -> u64 {
    *state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

#[test]
fn native_ctor_to_string_preserves_distinct_ecma262_names() {
    let mut tab = new_tab();
    let ctors = [
        ("Object", "function Object() { [native code] }"),
        ("DataView", "function DataView() { [native code] }"),
        ("ArrayBuffer", "function ArrayBuffer() { [native code] }"),
        ("Array", "function Array() { [native code] }"),
        ("Map", "function Map() { [native code] }"),
        ("Set", "function Set() { [native code] }"),
        ("Promise", "function Promise() { [native code] }"),
        ("WeakMap", "function WeakMap() { [native code] }"),
        ("WeakSet", "function WeakSet() { [native code] }"),
        ("WeakRef", "function WeakRef() { [native code] }"),
        ("Uint8Array", "function Uint8Array() { [native code] }"),
        ("Uint32Array", "function Uint32Array() { [native code] }"),
        ("Date", "function Date() { [native code] }"),
        ("RegExp", "function RegExp() { [native code] }"),
        ("Function", "function Function() { [native code] }"),
        ("Error", "function Error() { [native code] }"),
        ("TypeError", "function TypeError() { [native code] }"),
        ("Symbol", "function Symbol() { [native code] }"),
        ("Proxy", "function Proxy() { [native code] }"),
    ];
    let mut seen = Vec::with_capacity(ctors.len());
    for (name, expected) in ctors {
        let got = eval_str(&mut tab, &format!("Function.prototype.toString.call({name})"));
        assert_eq!(got, expected, "unexpected toString for {name}");
        assert_eq!(
            eval_str(&mut tab, &format!("{name}.toString()")),
            expected,
            "direct toString mismatch for {name}"
        );
        for &(prev_name, ref prev_got) in &seen {
            assert_ne!(
                &got, prev_got,
                "native constructors {name} and {prev_name} must have distinct toString()"
            );
        }
        seen.push((name, got));
    }

    let bound_out = eval_str(
        &mut tab,
        "function sampleTarget() { return 1; } \
         const bu = sampleTarget.bind(null); \
         const bn = Object.bind(null); \
         const ba = (() => {}).bind(null); \
         [ \
             Function.prototype.toString.call(bu), \
             Object.getOwnPropertyDescriptor(bu, 'name').value, \
             Function.prototype.toString.call(bn), \
             bn.name, \
             Function.prototype.toString.call(ba), \
             Object.getOwnPropertyDescriptor(globalThis, 'window').get.toString(), \
             Object.getOwnPropertyDescriptor(ArrayBuffer.prototype, 'byteLength').get.toString(), \
             Object.getOwnPropertyDescriptor(DataView.prototype, 'byteLength').get.toString(), \
             Function.prototype.toString.call(sampleTarget) \
         ].join('|')",
    );
    let bp: Vec<&str> = bound_out.split('|').collect();
    assert_eq!(bp.len(), 9, "bound_out={bound_out}");
    assert_eq!(bp[0], "function () { [native code] }");
    assert_eq!(bp[1], "bound sampleTarget");
    assert_eq!(bp[2], "function () { [native code] }");
    assert_eq!(bp[3], "bound Object");
    assert_eq!(bp[4], "function () { [native code] }");
    assert_eq!(bp[5], "function get window() { [native code] }");
    assert_eq!(bp[6], "function byteLength() { [native code] }");
    assert_eq!(bp[7], "function byteLength() { [native code] }");
    assert_ne!(bp[0], bp[8]);
    assert_ne!(bp[2], "function Object() { [native code] }");
}

#[test]
fn lodash_style_to_source_discriminates_plain_object_from_dataview() {
    let mut rng = 0x2026_1220_0022_0001u64;
    let mut tab = new_tab();

    let preamble = r#"
        function toSource(fn) {
            if (fn != null) {
                try { return Function.prototype.toString.call(fn); } catch (e) {}
                try { return fn + ''; } catch (e) {}
            }
            return '';
        }
        const dataViewCtorString = toSource(DataView);
        const mapCtorString = toSource(Map);
        const promiseCtorString = toSource(Promise);
        const setCtorString = toSource(Set);
        const weakMapCtorString = toSource(WeakMap);
        const baseToString = Object.prototype.toString;
        function fallbackTag(value) {
            const raw = baseToString.call(value);
            if (raw !== '[object Object]') return raw;
            const ctor = value && value.constructor;
            if (typeof ctor === 'function') {
                switch (toSource(ctor)) {
                    case dataViewCtorString: return '[object DataView]';
                    case mapCtorString: return '[object Map]';
                    case promiseCtorString: return '[object Promise]';
                    case setCtorString: return '[object Set]';
                    case weakMapCtorString: return '[object WeakMap]';
                }
            }
            return raw;
        }
    "#;
    let _ = tab.eval_zerojs(preamble).expect("lodash preamble eval");

    for _ in 0..24 {
        let len = ((splitmix64(&mut rng) % 32) + 1) as usize;
        let nonce = splitmix64(&mut rng) & 0xFFFF_FFFF;
        let out = eval_str(
            &mut tab,
            &format!(
                "(() => {{ \
                    const plain = {{ k_{nonce}: {nonce}, isOpen: true }}; \
                    const ab = new ArrayBuffer({len}); \
                    const dv = new DataView(ab); \
                    const mp = new Map(); \
                    const st = new Set(); \
                    const wm = new WeakMap(); \
                    return [ \
                        fallbackTag(plain), \
                        fallbackTag(dv), \
                        fallbackTag(ab), \
                        fallbackTag(mp), \
                        fallbackTag(st), \
                        fallbackTag(wm), \
                        dataViewCtorString === toSource(Object) \
                    ].join('|'); \
                }})()"
            ),
        );
        let parts: Vec<&str> = out.split('|').collect();
        assert_eq!(parts.len(), 7, "out={out}");
        assert_eq!(parts[0], "[object Object]");
        assert_eq!(parts[1], "[object DataView]");
        assert_eq!(parts[2], "[object ArrayBuffer]");
        assert_eq!(parts[3], "[object Map]");
        assert_eq!(parts[4], "[object Set]");
        assert_eq!(parts[5], "[object WeakMap]");
        assert_eq!(parts[6], "false");
        assert_ne!(parts[0], parts[1]);
        assert_ne!(parts[0], parts[2]);
    }
}

#[test]
fn dataview_and_arraybuffer_tostringtag_descriptors_and_override_counterfactual() {
    let mut rng = 0xD0A7_AB0F_1220_0002u64;

    // Cold VM checks before constructing any ArrayBuffer or DataView instance.
    for (ctor, expected_tag) in [("DataView", "DataView"), ("ArrayBuffer", "ArrayBuffer")] {
        let mut cold = new_tab();
        assert!(
            !cold.vm_mut().well_known_syms.contains_key("toStringTag"),
            "BrowserTab::new must remain cold for toStringTag"
        );
        let cold_tag = eval_str(&mut cold, &format!("{ctor}.prototype[Symbol.toStringTag]"));
        assert_eq!(cold_tag, expected_tag, "cold proto tag mismatch for {ctor}");

        let mut cold_in = new_tab();
        let has_in = eval_str(
            &mut cold_in,
            &format!("String(Symbol.toStringTag in {ctor}.prototype) + '|' + String(Object.hasOwn({ctor}.prototype, Symbol.toStringTag))"),
        );
        assert_eq!(has_in, "true|true", "cold in/hasOwn mismatch for {ctor}");

        let desc = eval_str(
            &mut cold,
            &format!(
                "(() => {{ \
                    const d = Object.getOwnPropertyDescriptor({ctor}.prototype, Symbol.toStringTag); \
                    return [d.value, d.writable, d.enumerable, d.configurable].join('|'); \
                }})()"
            ),
        );
        assert_eq!(
            desc,
            format!("{expected_tag}|false|false|true"),
            "descriptor mismatch for {ctor}"
        );
        let plain_tag = eval_str(&mut cold, "Object.prototype.toString.call({})");
        assert_eq!(plain_tag, "[object Object]");
        assert_ne!(format!("[object {cold_tag}]"), plain_tag);
    }

    // Forbidden intrinsic check: Boolean.prototype and String.prototype must NOT gain @@toStringTag.
    let mut guard_tab = new_tab();
    assert_eq!(
        eval_str(
            &mut guard_tab,
            "[Symbol.toStringTag in Boolean.prototype, Symbol.toStringTag in String.prototype].join('|')"
        ),
        "false|false"
    );

    // SplitMix64 override counterfactuals on prototypes and instances.
    // Note: deleting Symbol.toStringTag from an intrinsic prototype is blocked by the
    // capability lattice (`reg_mop_cap.rs::guard_intrinsic_desc`); instance delete restores
    // the prototype tag cleanly.
    for _ in 0..16 {
        let nonce = splitmix64(&mut rng) & 0xFFFF_FFFF;
        let len = ((splitmix64(&mut rng) % 24) + 1) as usize;
        let mut tab = new_tab();
        let out = eval_str(
            &mut tab,
            &format!(
                "(() => {{ \
                    const ab = new ArrayBuffer({len}); \
                    const dv = new DataView(ab); \
                    const abBefore = Object.prototype.toString.call(ab); \
                    const dvBefore = Object.prototype.toString.call(dv); \
                    Object.defineProperty(dv, Symbol.toStringTag, {{ value: 'Inst_{nonce}', configurable: true }}); \
                    const dvInst = Object.prototype.toString.call(dv); \
                    const delInst = delete dv[Symbol.toStringTag]; \
                    const dvRestored = Object.prototype.toString.call(dv); \
                    Object.defineProperty(ArrayBuffer.prototype, Symbol.toStringTag, {{ value: 'AB_{nonce}', configurable: true }}); \
                    Object.defineProperty(DataView.prototype, Symbol.toStringTag, {{ value: 'DV_{nonce}', configurable: true }}); \
                    const abAfter = Object.prototype.toString.call(ab); \
                    const dvAfter = Object.prototype.toString.call(dv); \
                    const dvFresh = Object.prototype.toString.call(new DataView(ab)); \
                    return [abBefore, dvBefore, dvInst, delInst, dvRestored, abAfter, dvAfter, dvFresh].join('|'); \
                }})()"
            ),
        );
        let parts: Vec<&str> = out.split('|').collect();
        assert_eq!(parts.len(), 8, "out={out}");
        assert_eq!(parts[0], "[object ArrayBuffer]");
        assert_eq!(parts[1], "[object DataView]");
        assert_eq!(parts[2], format!("[object Inst_{nonce}]"));
        assert_ne!(parts[1], parts[2]);
        assert_eq!(parts[3], "true");
        assert_eq!(parts[4], "[object DataView]");
        assert_eq!(parts[5], format!("[object AB_{nonce}]"));
        assert_eq!(parts[6], format!("[object DV_{nonce}]"));
        assert_eq!(parts[7], format!("[object DV_{nonce}]"));
        assert_ne!(parts[0], parts[5]);
        assert_ne!(parts[1], parts[6]);
        let proto_del = tab.eval_zerojs("delete DataView.prototype[Symbol.toStringTag]");
        assert!(
            matches!(proto_del, Err(blindbrowser::zero_js_ast::JsTrap::PrototypePollutionBlocked)),
            "intrinsic proto delete must stay blocked, got {proto_del:?}"
        );
    }
}
