use blindbrowser::{parse_html5, JsPolicy, JsTrap, RegVm};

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
fn corejs_delete_function_proto_tostring_and_primordial_guards_counterfactual() {
    let mut rng = 0x5630_3032_3131_F001u64;
    let s1 = (splitmix64(&mut rng) & 0xFFFF) + 101;
    let s2 = (splitmix64(&mut rng) & 0xFFFF) + 70_101;
    assert_ne!(s1, s2);

    let run_case = |seed: u64| -> String {
        let mut vm = new_vm();
        let src = format!(
            "const delRes = delete Function.prototype['toString'];\n\
             Object.defineProperty(Function.prototype, 'toString', {{\n\
                 value: function() {{ return 'fn_tag_{seed}'; }},\n\
                 writable: true,\n\
                 configurable: true\n\
             }});\n\
             function sample_{seed}() {{ return {seed}; }}\n\
             [typeof delRes, Function.prototype.toString.call(sample_{seed})].join('|');"
        );
        let out = vm.eval_ts(&src).expect("delete Function.prototype.toString + defineProperty");
        for atk in [
            format!("Object.prototype.polluted_{seed} = 1;"),
            format!("Array.prototype.evil_{seed} = 1;"),
            "Object.setPrototypeOf(Object.prototype, {});".to_string(),
            "delete Array.prototype.entries;".to_string(),
            format!("delete Function.prototype.pwn_{seed};"),
            "delete Function.prototype.__proto__;".to_string(),
            "delete Function.prototype.constructor;".to_string(),
        ] {
            let err = vm.eval_ts(&atk);
            assert!(
                matches!(err, Err(JsTrap::PrototypePollutionBlocked)),
                "expected PrototypePollutionBlocked for `{atk}`, got {err:?}"
            );
        }
        vm.format_word(out)
    };

    let r1 = run_case(s1);
    let r2 = run_case(s2);
    assert_eq!(r1, format!("boolean|fn_tag_{s1}"));
    assert_eq!(r2, format!("boolean|fn_tag_{s2}"));
    assert_ne!(r1, r2);
}

#[test]
fn webidl_global_event_target_default_this_counterfactual() {
    let mut rng = 0x5630_3032_3131_F002u64;
    let s1 = (splitmix64(&mut rng) & 0xFFFF) + 211;
    let s2 = (splitmix64(&mut rng) & 0xFFFF) + 80_211;
    assert_ne!(s1, s2);

    let run_case = |seed: u64| -> String {
        let mut vm = new_vm();
        let mut doc = parse_html5("<!doctype html><html><body></body></html>");
        let src = format!(
            "\"use strict\";\n\
             let log = [];\n\
             const p = Window.prototype, r = p.addEventListener;\n\
             p.addEventListener = function(a, b, c) {{ return r.apply(this, [a, b, c]); }};\n\
             const h1 = function(ev) {{ log.push('w:' + ev.type + ':{seed}'); }};\n\
             addEventListener('ev_a_{seed}', h1);\n\
             const h2 = function(ev) {{ log.push('et:' + ev.type + ':{seed}'); }};\n\
             EventTarget.prototype.addEventListener.apply(undefined, ['ev_b_{seed}', h2]);\n\
             EventTarget.prototype.addEventListener.call(null, 'ev_c_{seed}', h2);\n\
             EventTarget.prototype.removeEventListener.call(null, 'ev_c_{seed}', h2);\n\
             window.dispatchEvent(new Event('ev_a_{seed}'));\n\
             EventTarget.prototype.dispatchEvent.apply(undefined, [new Event('ev_b_{seed}')]);\n\
             window.dispatchEvent(new Event('ev_c_{seed}'));\n\
             log.join('|');"
        );
        let out = vm
            .eval_ts_with_doc(&src, Some(&mut doc))
            .expect("WebIDL [Global] EventTarget default-this binding");
        vm.format_word(out)
    };

    let r1 = run_case(s1);
    let r2 = run_case(s2);
    assert_eq!(
        r1,
        format!("w:ev_a_{s1}:{s1}|et:ev_b_{s1}:{s1}")
    );
    assert_eq!(
        r2,
        format!("w:ev_a_{s2}:{s2}|et:ev_b_{s2}:{s2}")
    );
    assert_ne!(r1, r2);
}

#[test]
fn document_node_tree_methods_counterfactual() {
    let mut rng = 0x5630_3032_3131_F003u64;
    let s1 = (splitmix64(&mut rng) & 0xFFFF) + 317;
    let s2 = (splitmix64(&mut rng) & 0xFFFF) + 90_317;
    assert_ne!(s1, s2);

    let run_case = |seed: u64| -> (String, String) {
        let mut vm = new_vm();
        let mut doc = parse_html5("<!doctype html><html><body></body></html>");
        let src = format!(
            "const a = document.createElement('div');\n\
             a.id = 'node_a_{seed}';\n\
             const b = document.createElement('span');\n\
             b.id = 'node_b_{seed}';\n\
             const c = document.createElement('p');\n\
             c.id = 'node_c_{seed}';\n\
             const appRet = document.appendChild(a);\n\
             const insRet = document.insertBefore(b, a);\n\
             const repRet = document.replaceChild(c, b);\n\
             const beforeRm = [\n\
                 appRet === a,\n\
                 insRet === b,\n\
                 repRet === b,\n\
                 document.hasChildNodes(),\n\
                 document.contains(a),\n\
                 document.contains(c),\n\
                 document.contains(b),\n\
                 document.contains(document),\n\
                 document.getRootNode() === document,\n\
                 document.cloneNode(false) !== null,\n\
                 document.getElementById('node_a_{seed}') === a,\n\
                 document.getElementById('node_c_{seed}') === c\n\
             ].join('|');\n\
             document.removeChild(a);\n\
             const afterRm = [document.contains(a), document.contains(c), '{seed}'].join('|');\n\
             [beforeRm, afterRm].join('::');"
        );
        let out = vm
            .eval_ts_with_doc(&src, Some(&mut doc))
            .expect("Document : Node tree methods");
        let formatted = vm.format_word(out);
        let (before, after) = formatted.split_once("::").expect("separator");
        (before.to_string(), after.to_string())
    };

    let (b1, a1) = run_case(s1);
    let (b2, a2) = run_case(s2);
    let exp_before = "true|true|true|true|true|true|false|true|true|true|true|true";
    assert_eq!(b1, exp_before);
    assert_eq!(b2, exp_before);
    assert_eq!(a1, format!("false|true|{s1}"));
        assert_eq!(a2, format!("false|true|{s2}"));
        assert_ne!(a1, a2);
    }

#[test]
fn ecma_intrinsic_tostringtag_and_security_counterfactual() {
    let mut rng = 0x5630_3032_3131_F004u64;
    let s1 = (splitmix64(&mut rng) & 0xFFFF) + 401;
    let s2 = (splitmix64(&mut rng) & 0xFFFF) + 50_401;
    assert_ne!(s1, s2);

    let run_case = |seed: u64| -> String {
        let mut vm = new_vm();
        let src = format!(
            "const pt = 'Prom_{seed}', st = 'Sym_{seed}', mt = 'Map_{seed}', et = 'ET_{seed}';\n\
             Object.defineProperty(Promise.prototype, Symbol.toStringTag, {{ configurable: true, value: pt }});\n\
             Object.defineProperty(Symbol.prototype, Symbol.toStringTag, {{ configurable: true, value: st }});\n\
             Object.defineProperty(Map.prototype, Symbol.toStringTag, {{ configurable: true, value: mt }});\n\
             Object.defineProperty(EventTarget.prototype, Symbol.toStringTag, {{ configurable: true, value: et }});\n\
             [\n\
                 Promise.prototype[Symbol.toStringTag],\n\
                 Object.prototype.toString.call(Promise.resolve({seed})),\n\
                 Symbol.prototype[Symbol.toStringTag],\n\
                 Object.prototype.toString.call(Symbol('s_{seed}')),\n\
                 Map.prototype[Symbol.toStringTag],\n\
                 Object.prototype.toString.call(new Map()),\n\
                 EventTarget.prototype[Symbol.toStringTag],\n\
                 Object.prototype.toString.call(Event),\n\
                 +'{seed}' + 1\n\
             ].join('|');"
        );
        let out = vm.eval_ts(&src).expect("toStringTag defineProperty on tagged intrinsics");
        for atk in [
            "Object.defineProperty(Object.prototype, Symbol.toStringTag, { value: 'Evil' });".to_string(),
            "Promise.prototype[Symbol.toStringTag] = {};".to_string(),
            "Object.defineProperty(Promise.prototype, Symbol.toStringTag, { value: function() {} });".to_string(),
            "Object.defineProperty(Symbol.prototype, Symbol.toStringTag, { get() { return 'X'; } });".to_string(),
            format!("Promise.prototype.evil_{seed} = 1;"),
            "Object.defineProperty(EventTarget.prototype, Symbol.toStringTag, { value: {} });".to_string(),
        ] {
            let err = vm.eval_ts(&atk);
            assert!(
                matches!(err, Err(JsTrap::PrototypePollutionBlocked)),
                "expected PrototypePollutionBlocked for `{atk}`, got {err:?}"
            );
        }
        vm.format_word(out)
    };

    let r1 = run_case(s1);
    let r2 = run_case(s2);
    assert_eq!(
        r1,
        format!(
            "Prom_{s1}|[object Prom_{s1}]|Sym_{s1}|[object Sym_{s1}]|Map_{s1}|[object Map_{s1}]|ET_{s1}|[object Function]|{}",
            s1 + 1
        )
    );
    assert_eq!(
        r2,
        format!(
            "Prom_{s2}|[object Prom_{s2}]|Sym_{s2}|[object Sym_{s2}]|Map_{s2}|[object Map_{s2}]|ET_{s2}|[object Function]|{}",
            s2 + 1
        )
    );
    assert_ne!(r1, r2);
}

#[test]
fn reflect_construct_map_subclass_counterfactual() {
    let mut rng = 0x5630_3032_3131_F005u64;
    let s1 = (splitmix64(&mut rng) & 0xFFFF) + 601;
    let s2 = (splitmix64(&mut rng) & 0xFFFF) + 60_601;
    assert_ne!(s1, s2);

    let run_case = |seed: u64| -> String {
        let mut vm = new_vm();
        let src = format!(
            "function DefaultMap(factory) {{\n\
                 const self = Reflect.construct(Map, [], DefaultMap);\n\
                 self.factory = factory;\n\
                 return self;\n\
             }}\n\
             DefaultMap.prototype = Object.create(Map.prototype, {{\n\
                 constructor: {{ value: DefaultMap, writable: true, configurable: true }}\n\
             }});\n\
             DefaultMap.prototype.get = function(k) {{\n\
                 let v = Reflect.get(Object.getPrototypeOf(DefaultMap.prototype), 'get', this).call(this, k);\n\
                 if (v === undefined) {{ v = this.factory(k); this.set(k, v); }}\n\
                 return v;\n\
             }};\n\
             const dm = new DefaultMap(function(k) {{ return 'val_' + k + '_{seed}'; }});\n\
             [dm instanceof DefaultMap, dm instanceof Map, dm.get(null), dm.get(null)].join('|');"
        );
        let out = vm.eval_ts(&src).expect("Reflect.construct Map subclass");
        vm.format_word(out)
    };

    let r1 = run_case(s1);
    let r2 = run_case(s2);
    assert_eq!(r1, format!("true|true|val_null_{s1}|val_null_{s1}"));
    assert_eq!(r2, format!("true|true|val_null_{s2}|val_null_{s2}"));
    assert_ne!(r1, r2);
}

#[test]
fn ecma_unary_plus_tonumber_counterfactual() {
    let mut rng = 0x5630_3032_3131_F006u64;
    let s1 = (splitmix64(&mut rng) & 0xFFFF) + 701;
    let s2 = (splitmix64(&mut rng) & 0xFFFF) + 70_701;
    assert_ne!(s1, s2);

    let run_case = |seed: u64| -> String {
        let mut vm = new_vm();
        let src = format!(
            "const obj = {{ valueOf() {{ return ' {seed} '; }} }};\n\
             [\n\
                 +'' === 0,\n\
                 +'  \\t\\n' === 0,\n\
                 +null === 0,\n\
                 +[] === 0,\n\
                 +false === 0,\n\
                 +true === 1,\n\
                 +'0x10' === 16,\n\
                 +'0b101' === 5,\n\
                 +'0o17' === 15,\n\
                 Number.isNaN(+'inf'),\n\
                 Number.isNaN(+undefined),\n\
                 +('  ' + {seed} + '\\t') === {seed},\n\
                 +obj\n\
             ].join('|');"
        );
        let out = vm.eval_ts(&src).expect("ECMA-262 ToNumber unary plus");
        for trap_src in [
            "+1n;".to_string(),
            format!("+Symbol('sym_{seed}');"),
            format!("-Symbol('sym_{seed}');"),
        ] {
            let err = vm.eval_ts(&trap_src);
            assert!(
                matches!(err, Err(JsTrap::TypeError(_))),
                "expected TypeError for `{trap_src}`, got {err:?}"
            );
        }
        vm.format_word(out)
    };

    let r1 = run_case(s1);
    let r2 = run_case(s2);
    assert_eq!(
        r1,
        format!("true|true|true|true|true|true|true|true|true|true|true|true|{s1}")
    );
    assert_eq!(
        r2,
        format!("true|true|true|true|true|true|true|true|true|true|true|true|{s2}")
    );
    assert_ne!(r1, r2);
}

#[test]
fn webidl_proto_tearoff_receiver_catch_type_error_counterfactual() {
    let mut rng = 0x5630_3032_3131_F007u64;
    let s1 = (splitmix64(&mut rng) & 0xFFFF) + 801;
    let s2 = (splitmix64(&mut rng) & 0xFFFF) + 80_801;
    assert_ne!(s1, s2);

    let run_case = |seed: u64| -> String {
        let mut vm = new_vm();
        let mut doc = parse_html5("<!doctype html><html><body><div id='x'></div></body></html>");
        let src = format!(
            "let log = [];\n\
             for (const fn_call of [\n\
                 () => Element.prototype.getAttribute.call(null, 'id_{seed}'),\n\
                 () => Element.prototype.getAttribute.call({{}}, 'id_{seed}'),\n\
                 () => Document.prototype.getElementById.call(null, 'x'),\n\
                 () => Document.prototype.getElementById.call({{}}, 'x'),\n\
             ]) {{\n\
                 try {{ fn_call(); log.push('no'); }}\n\
                 catch (e) {{ log.push(String(e instanceof TypeError) + ':' + e.name); }}\n\
             }}\n\
             const el = document.getElementById('x');\n\
             el.setAttribute('data-seed', '{seed}');\n\
             log.push(Element.prototype.getAttribute.call(el, 'data-seed'));\n\
             log.join('|');"
        );
        let out = vm
            .eval_ts_with_doc(&src, Some(&mut doc))
            .expect("WebIDL tearoff receiver check + catchable TypeError");
        let uncaught = vm.eval_ts_with_doc(
            "Element.prototype.getAttribute.call(null, 'id');",
            Some(&mut doc),
        );
        assert!(
            matches!(uncaught, Err(JsTrap::TypeError(_))),
            "uncaught receiver violation must remain JsTrap::TypeError, got {uncaught:?}"
        );
        vm.format_word(out)
    };

    let r1 = run_case(s1);
    let r2 = run_case(s2);
    let prefix = "true:TypeError|true:TypeError|true:TypeError|true:TypeError";
    assert_eq!(r1, format!("{prefix}|{s1}"));
    assert_eq!(r2, format!("{prefix}|{s2}"));
    assert_ne!(r1, r2);
}

#[test]
fn webidl_obj_proto_non_new_and_apply_catch_type_error_counterfactual() {
    let mut rng = 0x5630_3032_3131_F008u64;
    let s1 = (splitmix64(&mut rng) & 0xFFFF) + 901;
    let s2 = (splitmix64(&mut rng) & 0xFFFF) + 90_901;
    assert_ne!(s1, s2);

    let run_case = |seed: u64| -> String {
        let mut vm = new_vm();
        let mut doc = parse_html5("<!doctype html><html><body><div id='x'></div></body></html>");
        let src = format!(
            "const el = document.getElementById('x');\n\
             const ok_proto = [\n\
                 Element.prototype.hasOwnProperty.call(Element.prototype, 'getAttribute'),\n\
                 Node.prototype.isPrototypeOf(el),\n\
                 Document.prototype.hasOwnProperty.call(Document.prototype, 'getElementById'),\n\
                 typeof Document.prototype.toString.call(Document.prototype) === 'string'\n\
             ];\n\
             let caught = [];\n\
             for (const fn_call of [\n\
                 () => URL.prototype.toString.call(null),\n\
                 () => Event('ev_{seed}'),\n\
                 () => URL('https://example.test/{seed}'),\n\
                 () => ({{}}).missingMethod_{seed}(),\n\
                 () => Function.prototype.apply.call(null, el, []),\n\
                 () => Element.prototype.getAttribute.apply(null, [])\n\
             ]) {{\n\
                 try {{ fn_call(); caught.push('no'); }}\n\
                 catch (e) {{ caught.push(String(e instanceof TypeError) + ':' + e.name); }}\n\
             }}\n\
             const ev = new Event('ev_{seed}');\n\
             const er = Error('msg_{seed}');\n\
             ok_proto.join(',') + '|' + caught.join(',') + '|' + ev.type + '|' + er.message;"
        );
        let out = vm
            .eval_ts_with_doc(&src, Some(&mut doc))
            .expect("Object.prototype exemption, WebIDL non-new TypeError, apply TypeError");
        let uncaught_ctor = vm.eval_ts_with_doc("Event('uncaught');", Some(&mut doc));
        assert!(
            matches!(uncaught_ctor, Err(JsTrap::TypeError(_))),
            "uncaught Event() without new must remain JsTrap::TypeError, got {uncaught_ctor:?}"
        );
        let proto_pollute = vm.eval_ts("try { ({}).__proto__.polluted = 1; } catch (e) {}");
        assert!(
            matches!(proto_pollute, Err(JsTrap::PrototypePollutionBlocked)),
            "PrototypePollutionBlocked must stay uncatchable, got {proto_pollute:?}"
        );
        vm.format_word(out)
    };

    let r1 = run_case(s1);
    let r2 = run_case(s2);
    let expected_caught =
        "true:TypeError,true:TypeError,true:TypeError,true:TypeError,true:TypeError,true:TypeError";
    assert_eq!(
        r1,
        format!("true,true,true,true|{expected_caught}|ev_{s1}|msg_{s1}")
    );
    assert_eq!(
        r2,
        format!("true,true,true,true|{expected_caught}|ev_{s2}|msg_{s2}")
    );
    assert_ne!(r1, r2);
}

#[test]
fn ecma_promise_species_constructor_and_corejs_detection_counterfactual() {
    let mut rng = 0x5630_3032_3131_F009u64;
    let s1 = (splitmix64(&mut rng) & 0xFFFF) + 1_101;
    let s2 = (splitmix64(&mut rng) & 0xFFFF) + 91_101;
    assert_ne!(s1, s2);

    let run_case = |seed: u64| -> String {
        let mut vm = new_vm();
        let src = format!(
            "const sp = Symbol.species;\n\
             const ctorsOk = [\n\
                 Promise[sp] === Promise,\n\
                 Array[sp] === Array,\n\
                 Map[sp] === Map,\n\
                 Set[sp] === Set,\n\
                 RegExp[sp] === RegExp,\n\
                 Uint8Array[sp] === Uint8Array\n\
             ].every(Boolean);\n\
             const desc = Object.getOwnPropertyDescriptor(Promise, sp);\n\
             const marker = {{ tag: 'm_{seed}' }};\n\
             const descOk = !!desc && typeof desc.get === 'function'\n\
                 && desc.get.call(marker) === marker && desc.configurable === true;\n\
             let resolvedVal = -1;\n\
             const FakePromise = function(exec) {{\n\
                 this.kind = 'fake_{seed}';\n\
                 exec(\n\
                     function(v) {{ resolvedVal = v; }},\n\
                     function(e) {{ resolvedVal = -999; }}\n\
                 );\n\
             }};\n\
             const p = Promise.resolve({seed});\n\
             const sameResolve = Promise.resolve(p) === p;\n\
             const ctorObj = p.constructor = {{}};\n\
             ctorObj[sp] = FakePromise;\n\
             const diffResolve = Promise.resolve(p) !== p;\n\
             const derived = p.then(function(x) {{ return x + 1; }});\n\
             const subOk = derived instanceof FakePromise;\n\
             let iterDone = false;\n\
             const iterObj = {{}};\n\
             iterObj[Symbol.iterator] = function() {{\n\
                 return {{ next: function() {{ return {{ done: iterDone = true }}; }} }};\n\
             }};\n\
             Promise.all(iterObj).catch(function() {{}});\n\
             const setSpeciesSkipped = !!Promise[sp];\n\
             const arrC = []; arrC.constructor = {{ tag: 'a_{seed}' }};\n\
             const mapC = new Map(); mapC.constructor = {{ tag: 'm_{seed}' }};\n\
             const setC = new Set(); setC.constructor = {{ tag: 's_{seed}' }};\n\
             const u8C = new Uint8Array(1); u8C.constructor = {{ tag: 'u_{seed}' }};\n\
             const containerOk = arrC.constructor.tag === 'a_{seed}'\n\
                 && mapC.constructor.tag === 'm_{seed}'\n\
                 && setC.constructor.tag === 's_{seed}'\n\
                 && u8C.constructor.tag === 'u_{seed}';\n\
             const protoThenIntact = typeof Promise.prototype.then === 'function';\n\
             Promise.resolve(1).then(function() {{\n\
                 return [\n\
                     ctorsOk, descOk, sameResolve, diffResolve, subOk,\n\
                     iterDone, setSpeciesSkipped, containerOk, protoThenIntact,\n\
                     derived.kind, resolvedVal\n\
                 ].join('|');\n\
             }});"
        );
        let prom = vm.eval_ts(&src).expect("Promise @@species positive counterfactual");
        let pid = prom.as_prom_id().expect("outer Promise result");
        let settled = vm.promises.get(pid as usize).expect("settled outer promise");
        assert!(settled.settled && !settled.rejected);
        let out_str = vm.format_word(settled.value);

        for atk in [
            "Promise.prototype.then = function() { return 'hijack'; };",
            "(function() { 'use strict'; Promise.prototype.then = 1; })();",
            "try { Promise.prototype.constructor = {}; } catch (e) {}",
            "try { delete Promise.prototype.constructor; } catch (e) {}",
            "try { delete Promise.prototype.then; } catch (e) {}",
            &format!("try {{ Promise.prototype.evil_{seed} = 1; }} catch (e) {{}}"),
            "try { Object.defineProperty(Promise, Symbol.species, { get: () => 1 }); } catch (e) {}",
            "try { Promise[Symbol.species] = 1; } catch (e) {}",
            "try { delete Promise[Symbol.species]; } catch (e) {}",
        ] {
            let err = vm.eval_ts(atk);
            assert!(
                matches!(err, Err(JsTrap::PrototypePollutionBlocked)),
                "expected uncatchable PrototypePollutionBlocked for `{atk}`, got {err:?}"
            );
        }
        out_str
    };

    let r1 = run_case(s1);
    let r2 = run_case(s2);
    assert_eq!(
        r1,
        format!("true|true|true|true|true|true|true|true|true|fake_{s1}|{}", s1 + 1)
    );
    assert_eq!(
        r2,
        format!("true|true|true|true|true|true|true|true|true|fake_{s2}|{}", s2 + 1)
    );
    assert_ne!(r1, r2);
}

#[test]
fn ecma_symbol_unscopables_regexp_promise_finally_and_raw_intrinsic_laws_counterfactual() {
    let mut rng = 0x5630_3032_3131_F010u64;
    let s1 = (splitmix64(&mut rng) & 0xFFFF) + 1_201;
    let s2 = (splitmix64(&mut rng) & 0xFFFF) + 92_201;
    assert_ne!(s1, s2);

    let run_case = |seed: u64| -> String {
        let mut vm = new_vm();
        let src = format!(
            "\"use strict\";\n\
             const sym = Symbol('s_{seed}');\n\
             const symBox = Object(sym);\n\
             const symOk = symBox instanceof Symbol\n\
                 && Object.getPrototypeOf(symBox) === Symbol.prototype\n\
                 && Object.prototype.toString.call(symBox) === '[object Symbol]';\n\
             const unsc = Array.prototype[Symbol.unscopables];\n\
             const unscOk = !!unsc && Object.getPrototypeOf(unsc) === null\n\
                 && unsc.includes === true && unsc.find === true\n\
                 && Array.prototype[Symbol.iterator] === Array.prototype.values\n\
                 && Array.prototype[Symbol.iterator].name === 'values';\n\
             const spDesc = Object.getOwnPropertyDescriptor(Symbol, 'species');\n\
             const symOwnOk = Object.hasOwn(Symbol, 'replace')\n\
                 && Object.prototype.hasOwnProperty.call(Symbol, 'iterator')\n\
                 && !!spDesc && spDesc.value === Symbol.species\n\
                 && spDesc.writable === false && spDesc.enumerable === false\n\
                 && spDesc.configurable === false;\n\
             const rxEmpty = /b*/g;\n\
             const mEmpty = rxEmpty.exec('a');\n\
             const liAfterEmpty = rxEmpty.lastIndex;\n\
             const arrEmpty = 'a'.match(/b*/g);\n\
             const namedM = /(?<a>b)/g.exec('b');\n\
             const repNamed = 'b'.replace(/(?<a>b)/g, '$<a>c_{seed}');\n\
             const reOk = !!mEmpty && mEmpty[0] === '' && liAfterEmpty === 0\n\
                 && Array.isArray(arrEmpty) && arrEmpty.length === 2\n\
                 && !!namedM && namedM.groups.a === 'b'\n\
                 && repNamed === 'bc_{seed}'\n\
                 && typeof RegExp.prototype[Symbol.match] === 'function'\n\
                 && typeof RegExp.prototype[Symbol.replace] === 'function'\n\
                 && typeof RegExp.prototype[Symbol.search] === 'function'\n\
                 && typeof RegExp.prototype[Symbol.split] === 'function';\n\
             let finLog = '';\n\
             Promise.prototype.finally.call(\n\
                 {{ then: function(onF, onR) {{ finLog = typeof onF + ':' + typeof onR; }} }},\n\
                 function() {{}}\n\
             );\n\
             const wmNativeOk = /native code/.test(String(WeakMap));\n\
             Function.prototype.toString = function() {{ return 'fn_{seed}'; }};\n\
             const fnAssignOk = Function.prototype.toString.call(function() {{}}) === 'fn_{seed}';\n\
             [symOk, unscOk, symOwnOk, reOk, finLog, wmNativeOk, fnAssignOk].join('|');"
        );
        let out = vm.eval_ts(&src).expect("law10 positive counterfactual");
        let direct_err = vm.eval_ts("'use strict'; Object.prototype.toString = function() {};");
        assert!(
            matches!(direct_err, Err(JsTrap::PrototypePollutionBlocked)),
            "expected PrototypePollutionBlocked for strict Object.prototype.toString = fn, got {direct_err:?}"
        );
        let sloppy_err = vm.eval_ts("Object.prototype.toString = function() { return 'x'; };");
        assert!(
            matches!(sloppy_err, Err(JsTrap::PrototypePollutionBlocked)),
            "expected PrototypePollutionBlocked for sloppy Object.prototype.toString = fn, got {sloppy_err:?}"
        );
        for atk in [
            format!("try {{ Object.prototype.evil_{seed} = 1; }} catch (e) {{}}"),
            format!("try {{ Array.prototype.evil_{seed} = 1; }} catch (e) {{}}"),
            format!("try {{ String.prototype.evil_{seed} = 1; }} catch (e) {{}}"),
            format!("try {{ RegExp.prototype.evil_{seed} = 1; }} catch (e) {{}}"),
            format!("try {{ Promise.prototype.evil_{seed} = 1; }} catch (e) {{}}"),
            format!("try {{ Function.prototype.evil_{seed} = 1; }} catch (e) {{}}"),
            format!("try {{ Uint8Array.prototype.evil_{seed} = 1; }} catch (e) {{}}"),
        ] {
            let err = vm.eval_ts(&atk);
            assert!(
                matches!(err, Err(JsTrap::PrototypePollutionBlocked)),
                "expected uncatchable PrototypePollutionBlocked for `{atk}`, got {err:?}"
            );
        }
        vm.format_word(out)
    };

    let r1 = run_case(s1);
    let r2 = run_case(s2);
    assert_eq!(r1, "true|true|true|true|function:function|true|true");
    assert_eq!(r2, "true|true|true|true|function:function|true|true");
    // Ensure seed-dependent output differs via repNamed check inside the VM:
    let mut vm1 = new_vm();
    let mut vm2 = new_vm();
    let w1 = vm1
        .eval_ts(&format!("'b'.replace(/(?<a>b)/g, '$<a>c_{s1}');"))
        .unwrap();
    let v1 = vm1.format_word(w1);
    let w2 = vm2
        .eval_ts(&format!("'b'.replace(/(?<a>b)/g, '$<a>c_{s2}');"))
        .unwrap();
    let v2 = vm2.format_word(w2);
    assert_eq!(v1, format!("bc_{s1}"));
    assert_eq!(v2, format!("bc_{s2}"));
    assert_ne!(v1, v2);
}
