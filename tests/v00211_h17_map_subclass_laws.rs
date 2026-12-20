//! Counterfactual ES6 container subclassing laws for `Map`, `Set`, and `Uint8Array`.
//!
//! Verifies prototype chain (`Object.getPrototypeOf`), `instanceof`, `super`
//! method dispatch, own-property storage (`this.factory`), multi-level subclassing,
//! `Reflect.construct`, `Object.setPrototypeOf`, and GC sweep clearing of dead
//! container subclass IDs without ABA slot aliasing.

#![forbid(unsafe_code)]

use blindbrowser::{BrowserTab, JsPolicy, JsVal};

fn splitmix64(state: &mut u64) -> u64 {
    *state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

fn new_tab(max_heap: usize) -> BrowserTab {
    let mut tab = BrowserTab::new(800, 600);
    let policy = JsPolicy {
        max_heap_objects: max_heap,
        max_fuel: 4_000_000,
        ..JsPolicy::browser_default()
    };
    tab.load_page(
        "https://example.invalid/",
        "<!doctype html><html><body></body></html>",
        "",
        policy,
    )
    .expect("load page");
    tab
}

fn eval_str(tab: &mut BrowserTab, js: &str) -> String {
    match tab.eval_zerojs(js).expect("eval_zerojs") {
        JsVal::Str(s) => s,
        other => panic!("expected JsVal::Str, got {other:?}"),
    }
}

#[test]
fn headless_ui_map_subclass_and_counterfactual_plain_map() {
    let mut seed = 0x1702_CAFE_BEEF_0001u64;
    let mut tab = new_tab(8_000);
    let key = format!("k_{}", splitmix64(&mut seed) % 100_000);
    let js = format!(
        r#"
        class MyMap extends Map {{
            constructor(f) {{
                super();
                this.factory = f;
            }}
            get(k) {{
                let v = super.get(k);
                if (v === undefined) {{
                    v = this.factory(k);
                    this.set(k, v);
                }}
                return v;
            }}
        }}
        class BareMap extends Map {{
            tag() {{ return this.size + 10; }}
        }}
        const m = new MyMap(() => new Set());
        const plain = new Map();
        const bare = new BareMap();
        const k = "{key}";
        const v1 = m.get(k);
        v1.add(7);
        const v2 = m.get(k);
        const pv = plain.get(k);
        const mSnap = [
            m instanceof MyMap,
            m instanceof Map,
            m instanceof Object,
            Object.getPrototypeOf(m) === MyMap.prototype,
            Object.getPrototypeOf(Object.getPrototypeOf(m)) === Map.prototype,
            v1 instanceof Set,
            v1 === v2,
            v2.has(7),
            m.size === 1,
            typeof bare.tag === "function",
            bare.tag() === 10,
            bare instanceof BareMap,
            Object.getPrototypeOf(bare) === BareMap.prototype
        ].join(",");
        const pSnap = [
            plain instanceof MyMap,
            plain instanceof Map,
            Object.getPrototypeOf(plain) === Map.prototype,
            pv === undefined
        ].join(",");
        mSnap + "|" + pSnap;
        "#
    );
    let out = eval_str(&mut tab, &js);
    let (m_snap, p_snap) = out.split_once('|').expect("pipe separator");
    assert_eq!(
        m_snap,
        "true,true,true,true,true,true,true,true,true,true,true,true,true",
        "MyMap/BareMap law failed: {out}"
    );
    assert_eq!(p_snap, "false,true,true,true", "plain Map law failed: {out}");
    assert_ne!(m_snap.split(',').next(), p_snap.split(',').next());
}

#[test]
fn set_u8a_multilevel_reflect_construct_and_set_proto() {
    let mut seed = 0x1702_5E70_08A0_0002u64;
    let mut tab = new_tab(8_000);
    let v_a = (splitmix64(&mut seed) % 200) as i32 + 1;
    let v_b = (splitmix64(&mut seed) % 50) as i32 + 1;
    let js = format!(
        r#"
        class MySet extends Set {{
            constructor() {{
                super();
                this.added = 0;
            }}
            add(v) {{
                this.added += 1;
                return super.add(v);
            }}
        }}
        class MyU8 extends Uint8Array {{
            constructor(n, lbl) {{
                super(n);
                this.label = lbl;
            }}
            doubleSum() {{
                let s = 0;
                for (let i = 0; i < this.length; i++) s += this[i];
                return s * 2;
            }}
        }}
        class BaseMap extends Map {{
            constructor(f) {{
                super();
                this.factory = f;
            }}
            get(k) {{
                let v = super.get(k);
                if (v === undefined) {{
                    v = this.factory(k);
                    this.set(k, v);
                }}
                return v;
            }}
        }}
        class SubMap extends BaseMap {{
            constructor(f, prefix) {{
                super(f);
                this.prefix = prefix;
            }}
            get(k) {{
                return super.get(this.prefix + k);
            }}
        }}
        const s = new MySet();
        const plainS = new Set();
        const sRet = s.add({v_a});
        const u = new MyU8(4, "hdr");
        const plainU = new Uint8Array(4);
        u[0] = {v_b};
        u[1] = 3;
        const sm = new SubMap((k) => k + "!", "p:");
        const smRes = sm.get("x");
        const rm = Reflect.construct(Map, [], BaseMap);
        rm.factory = (k) => "rc:" + k;
        const rmRes = rm.get("z");
        const rs = Reflect.construct(Set, [], MySet);
        const ru = Reflect.construct(Uint8Array, [2], MyU8);
        [
            s instanceof MySet,
            s instanceof Set,
            Object.getPrototypeOf(s) === MySet.prototype,
            sRet === s,
            s.has({v_a}),
            s.added === 1,
            !(plainS instanceof MySet),
            plainS.added === undefined,
            u instanceof MyU8,
            u instanceof Uint8Array,
            Object.getPrototypeOf(u) === MyU8.prototype,
            u.label === "hdr",
            u.doubleSum() === ({v_b} + 3) * 2,
            !(plainU instanceof MyU8),
            sm instanceof SubMap,
            sm instanceof BaseMap,
            sm instanceof Map,
            Object.getPrototypeOf(sm) === SubMap.prototype,
            smRes === "p:x!",
            rm instanceof BaseMap,
            rm instanceof Map,
            Object.getPrototypeOf(rm) === BaseMap.prototype,
            rmRes === "rc:z",
            rs instanceof MySet,
            rs instanceof Set,
            ru instanceof MyU8,
            ru instanceof Uint8Array
        ].join(",");
        "#
    );
    let out = eval_str(&mut tab, &js);
    let expected = vec!["true"; 27].join(",");
    assert_eq!(out, expected, "subclass law vector mismatch: {out}");
    let blocked = tab.eval_zerojs(
        r#"
        class GuardedMap extends Map {}
        const g = new GuardedMap();
        Object.setPrototypeOf(g, Map.prototype);
        "#,
    );
    assert!(
        matches!(blocked, Err(ref e) if format!("{e:?}").contains("PrototypePollutionBlocked")),
        "expected Policy A to block setPrototypeOf on Map subclass, got {blocked:?}"
    );
}

#[test]
fn gc_sweep_prevents_stale_container_subclass_aba() {
    let mut seed = 0x1702_6C5A_B4A4_0003u64;
    let rounds = 6usize;
    for round in 0..rounds {
        let churn = 120 + (splitmix64(&mut seed) % 120) as usize;
        let mut tab = new_tab(2_500);
        let js = format!(
            r#"
            class PoisonMap extends Map {{
                get() {{ return "POISON"; }}
            }}
            class PoisonSet extends Set {{
                has() {{ return true; }}
            }}
            class PoisonU8 extends Uint8Array {{
                badge() {{ return "POISON"; }}
            }}
            (function() {{
                for (let i = 0; i < {churn}; i++) {{
                    const pm = new PoisonMap();
                    pm.set("a", i);
                    const ps = new PoisonSet();
                    ps.add(i);
                    const pu = new PoisonU8(2);
                    pu[0] = i & 255;
                }}
            }})();
            let leaked = 0;
            for (let i = 0; i < 64; i++) {{
                const sink = {{ a: i, b: [i, i + 1], c: "s" + i }};
                if (!sink) leaked++;
            }}
            for (let i = 0; i < 40; i++) {{
                const m = new Map();
                const s = new Set();
                const u = new Uint8Array(2);
                if (m instanceof PoisonMap || m.get("a") !== undefined || Object.getPrototypeOf(m) !== Map.prototype) leaked++;
                if (s instanceof PoisonSet || s.has("missing") || Object.getPrototypeOf(s) !== Set.prototype) leaked++;
                if (u instanceof PoisonU8 || typeof u.badge === "function" || Object.getPrototypeOf(u) !== Uint8Array.prototype) leaked++;
            }}
            const control = new PoisonMap();
            const ctrlOk = (control instanceof PoisonMap) && (control.get("a") === "POISON");
            leaked + ":" + ctrlOk;
            "#
        );
        let out = eval_str(&mut tab, &js);
        assert_eq!(out, "0:true", "round {round} stale subclass ABA leak: {out}");
        let (leak_s, ctrl_s) = out.split_once(':').expect("colon");
        assert_ne!(leak_s, "1");
        assert_eq!(ctrl_s, "true");
    }
}
