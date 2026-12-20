//! ECMA-262 Sec 10.2.3 / 10.2.9 ordinary function own `"name"` and `"length"`
//! property descriptor laws (plus `Reflect.getOwnPropertyDescriptor` parity,
//! `props_obj` override via `Object.defineProperty`, and `toString()` preservation).

use blindbrowser::agent_dom::BrowserTab;
use blindbrowser::{JsPolicy, JsVal};

const SPLITMIX_GAMMA: u64 = 0x9E37_79B9_7F4A_7C15;
const SPLITMIX_MUL1: u64 = 0xBF58_476D_1CE4_E5B9;
const SPLITMIX_MUL2: u64 = 0x94D0_49BB_1331_11EB;

fn splitmix64(state: &mut u64) -> u64 {
    *state = state.wrapping_add(SPLITMIX_GAMMA);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(SPLITMIX_MUL1);
    z = (z ^ (z >> 27)).wrapping_mul(SPLITMIX_MUL2);
    z ^ (z >> 31)
}

fn new_tab() -> BrowserTab {
    let mut tab = BrowserTab::new(1280, 720);
    let mut pol = JsPolicy::browser_default();
    pol.max_fuel = 10_000_000;
    pol.max_heap_objects = 32_768;
    tab.load_page(
        "https://wpt.test/fn-name-desc.html",
        "<!doctype html><html><body>ok</body></html>",
        "",
        pol.clone(),
    )
    .expect("load base html");
    tab.vm_mut().policy = pol;
    tab
}

fn eval_str(tab: &mut BrowserTab, script: &str) -> String {
    match tab.eval_zerojs(script) {
        Ok(JsVal::Str(s)) => s,
        other => panic!("unexpected eval result: {other:?}"),
    }
}

#[test]
fn ordinary_fn_name_and_length_descriptors_match_ecma262_and_reflect() {
    let mut tab = new_tab();
    let out = eval_str(
        &mut tab,
        r#"(() => {
            function foo(a, b) { return a + b; }
            const arrow = (x, y, z) => x;
            const anon = function(p) { return p; };
            const nfe = function innerName(u, v, w, t) { return u; };

            const fmt = (d) => d === undefined
                ? "undef"
                : [typeof d.value, d.value, d.writable, d.enumerable, d.configurable, "get" in d, "set" in d].join(":");

            const fooNO = Object.getOwnPropertyDescriptor(foo, "name");
            const fooNR = Reflect.getOwnPropertyDescriptor(foo, "name");
            const fooLO = Object.getOwnPropertyDescriptor(foo, "length");
            const fooLR = Reflect.getOwnPropertyDescriptor(foo, "length");

            const arrNO = Object.getOwnPropertyDescriptor(arrow, "name");
            const arrNR = Reflect.getOwnPropertyDescriptor(arrow, "name");
            const arrLO = Object.getOwnPropertyDescriptor(arrow, "length");
            const arrLR = Reflect.getOwnPropertyDescriptor(arrow, "length");

            const anonNO = Object.getOwnPropertyDescriptor(anon, "name");
            const anonLO = Object.getOwnPropertyDescriptor(anon, "length");
            const nfeNO = Object.getOwnPropertyDescriptor(nfe, "name");
            const nfeLO = Object.getOwnPropertyDescriptor(nfe, "length");
            const bnd = foo.bind(null, 1);
            const bndAnon = (() => {}).bind(null);
            const bndNO = Object.getOwnPropertyDescriptor(bnd, "name");
            const bndNR = Reflect.getOwnPropertyDescriptor(bnd, "name");
            const bndLO = Object.getOwnPropertyDescriptor(bnd, "length");
            const bndAnonNO = Object.getOwnPropertyDescriptor(bndAnon, "name");

            if (fmt(fooNO) !== fmt(fooNR)) return "reflect-foo-name-mismatch";
            if (fmt(fooLO) !== fmt(fooLR)) return "reflect-foo-len-mismatch";
            if (fmt(arrNO) !== fmt(arrNR)) return "reflect-arr-name-mismatch";
            if (fmt(arrLO) !== fmt(arrLR)) return "reflect-arr-len-mismatch";
            if (fmt(bndNO) !== fmt(bndNR)) return "reflect-bnd-name-mismatch";

            if (!Object.hasOwn(foo, "name") || !Object.hasOwn(foo, "length")) return "foo-hasown";
            if (!Object.hasOwn(arrow, "name") || !Object.hasOwn(arrow, "length")) return "arr-hasown";
            if (!Object.hasOwn(bnd, "name") || !Object.hasOwn(bnd, "length")) return "bnd-hasown";
            if (!("name" in foo) || !Reflect.has(foo, "name")) return "foo-in";
            if (!("name" in arrow) || !Reflect.has(arrow, "name")) return "arr-in";
            if (!Object.prototype.hasOwnProperty.call(foo, "name")) return "foo-hop";
            if (!Object.prototype.hasOwnProperty.call(arrow, "name")) return "arr-hop";

            const fooKeys = Object.getOwnPropertyNames(foo);
            const fooRKeys = Reflect.ownKeys(foo);
            if (!fooKeys.includes("name") || !fooKeys.includes("length")) return "foo-keys:" + fooKeys.join(",");
            if (!fooRKeys.includes("name") || !fooRKeys.includes("length")) return "foo-rkeys";

            const fooDescs = Object.getOwnPropertyDescriptors(foo);
            if (fmt(fooDescs.name) !== fmt(fooNO)) return "descs-name-mismatch";
            if (fmt(fooDescs.length) !== fmt(fooLO)) return "descs-len-mismatch";

            return [
                fmt(fooNO),
                fmt(fooLO),
                fmt(arrNO),
                fmt(arrLO),
                fmt(anonNO),
                fmt(anonLO),
                fmt(nfeNO),
                fmt(nfeLO),
                fmt(bndNO),
                fmt(bndLO),
                fmt(bndAnonNO),
                foo.toString().includes("function foo"),
                !foo.toString().includes("[native code]"),
                arrow.toString().includes("=>"),
                !arrow.toString().includes("[native code]"),
                anon.toString().includes("function"),
                !anon.toString().includes("[native code]"),
            ].join("|");
        })()"#,
    );
    let parts: Vec<&str> = out.split('|').collect();
    assert_eq!(parts.len(), 17, "out={out}");
    let foo_name = parts[0];
    let foo_len = parts[1];
    let arr_name = parts[2];
    let arr_len = parts[3];
    let anon_name = parts[4];
    let anon_len = parts[5];
    let nfe_name = parts[6];
    let nfe_len = parts[7];
    let bnd_name = parts[8];
    let bnd_len = parts[9];
    let bnd_anon_name = parts[10];

    assert_eq!(foo_name, "string:foo:false:false:true:false:false");
    assert_eq!(foo_len, "number:2:false:false:true:false:false");
    assert_eq!(arr_name, "string::false:false:true:false:false");
    assert_eq!(arr_len, "number:3:false:false:true:false:false");
    assert_eq!(anon_name, "string::false:false:true:false:false");
    assert_eq!(anon_len, "number:1:false:false:true:false:false");
    assert_eq!(nfe_name, "string:innerName:false:false:true:false:false");
    assert_eq!(nfe_len, "number:4:false:false:true:false:false");
    assert_eq!(bnd_name, "string:bound foo:false:false:true:false:false");
    assert_eq!(bnd_len, "number:1:false:false:true:false:false");
    assert_eq!(bnd_anon_name, "string:bound :false:false:true:false:false");

    // Counterfactual: named vs anonymous arrows/functions MUST differ.
    assert_ne!(foo_name, arr_name);
    assert_ne!(foo_len, arr_len);
    assert_ne!(foo_name, nfe_name);
    assert_ne!(anon_len, nfe_len);
    assert_ne!(foo_name, bnd_name);
    assert_ne!(bnd_name, bnd_anon_name);

    // Zero regression on set_es2025.rs:298 fn.toString() formatting.
    assert_eq!(parts[11], "true");
    assert_eq!(parts[12], "true");
    assert_eq!(parts[13], "true");
    assert_eq!(parts[14], "true");
    assert_eq!(parts[15], "true");
    assert_eq!(parts[16], "true");
}

#[test]
fn fn_name_define_property_override_counterfactual_splitmix64() {
    let mut rng = 0x5E47_8123_2026_1220u64;
    let mut tab = new_tab();
    let mut prev_name = String::new();
    for i in 0..16 {
        let seed = splitmix64(&mut rng) & 0xFFFF_FFFF;
        let orig_name = format!("orig_{i}");
        let wrap_name = format!("wrap_{seed}");
        let script = format!(
            r#"(() => {{
                function {orig_name}(a, b) {{ return a + b; }}
                const before = Object.getOwnPropertyDescriptor({orig_name}, "name");
                const beforeR = Reflect.getOwnPropertyDescriptor({orig_name}, "name");
                if (!before || !before.configurable) return "not-configurable";
                if (before.value !== beforeR.value) return "before-reflect-mismatch";
                Object.defineProperty({orig_name}, "name", {{ value: "{wrap_name}", configurable: true }});
                const after = Object.getOwnPropertyDescriptor({orig_name}, "name");
                const afterR = Reflect.getOwnPropertyDescriptor({orig_name}, "name");
                const allD = Object.getOwnPropertyDescriptors({orig_name});
                if (after.value !== afterR.value) return "after-reflect-mismatch";
                if (allD.name.value !== after.value) return "descs-override-mismatch";
                const lenD = Object.getOwnPropertyDescriptor({orig_name}, "length");
                return [
                    before.value,
                    before.writable,
                    before.enumerable,
                    before.configurable,
                    after.value,
                    after.writable,
                    after.enumerable,
                    after.configurable,
                    lenD.value,
                    lenD.configurable,
                    {orig_name}.toString().includes("function"),
                    !{orig_name}.toString().includes("[native code]")
                ].join("|");
            }})()"#
        );
        let out = eval_str(&mut tab, &script);
        let parts: Vec<&str> = out.split('|').collect();
        assert_eq!(parts.len(), 12, "out={out}");
        assert_eq!(parts[0], orig_name);
        assert_eq!(parts[1], "false");
        assert_eq!(parts[2], "false");
        assert_eq!(parts[3], "true");
        assert_eq!(parts[4], wrap_name);
        assert_eq!(parts[5], "false");
        assert_eq!(parts[6], "false");
        assert_eq!(parts[7], "true");
        assert_eq!(parts[8], "2");
        assert_eq!(parts[9], "true");
        assert_eq!(parts[10], "true");
        assert_eq!(parts[11], "true");
        assert_ne!(parts[0], parts[4]);
        assert_ne!(parts[4], prev_name);
        prev_name = parts[4].to_string();
    }
}
