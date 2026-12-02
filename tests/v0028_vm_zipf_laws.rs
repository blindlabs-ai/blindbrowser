//! Counterfactual v0.0.2.8 Zipfian VM laws: Navigator identity derivation,
//! callable prototype-chain static property/accessor/ClassId inheritance with
//! sealed_proto boundaries, and bounded rust_reentry_depth CallDepthExceeded
//! traps with clean recovery.

#![forbid(unsafe_code)]

use blindbrowser::{parse_html_sanitized, JsPolicy, JsTrap, RegVm};

fn splitmix64(state: &mut u64) -> u64 {
    *state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

fn eval_str(vm: &mut RegVm, src: &str) -> Result<String, JsTrap> {
    let w = vm.eval_ts(src)?;
    Ok(vm.format_word(w))
}

#[test]
fn law1_navigator_app_version_counterfactual() {
    let mut rng = 0x517C_C1B7_2722_0A95u64;
    let v1 = (splitmix64(&mut rng) % 900) + 100;
    let v2 = (splitmix64(&mut rng) % 900) + 1100;
    assert_ne!(v1, v2);

    let run_nav = |ver_num: u64, arch: &str| -> String {
        let mut vm = RegVm::new(JsPolicy::browser_default());
        vm.install_web_apis();
        vm.host_env.version = format!("0.0.{ver_num}");
        vm.host_env.arch = arch.to_string();
        let expected_ua = vm.host_env.user_agent();
        let expected_av = expected_ua
            .strip_prefix("Mozilla/")
            .unwrap_or(&expected_ua)
            .to_string();
        let src = r#"
            [
                navigator.userAgent,
                navigator.appVersion,
                navigator.appName,
                navigator.appCodeName,
                navigator.product,
                navigator.productSub,
                navigator.appVersion.includes("5.0")
            ].join("|")
        "#;
        let out = eval_str(&mut vm, src).expect("navigator props must evaluate");
        let parts: Vec<&str> = out.split('|').collect();
        assert_eq!(parts[0], expected_ua);
        assert_eq!(parts[1], expected_av);
        assert_eq!(parts[2], "Netscape");
        assert_eq!(parts[3], "Mozilla");
        assert_eq!(parts[4], "Gecko");
        assert_eq!(parts[5], "20030107");
        assert_eq!(parts[6], "true");
        out
    };

    let nav1 = run_nav(v1, "x86_64");
    let nav2 = run_nav(v2, "aarch64");
    assert_ne!(nav1, nav2, "varying HostEnv must produce distinct appVersion");
}

#[test]
fn law2_callable_proto_chain_and_sealed_boundary_counterfactual() {
    let mut rng = 0xA24B_AEED_48B1_77D3u64;
    let s1 = (splitmix64(&mut rng) % 500) + 17;
    let s2 = (splitmix64(&mut rng) % 500) + 600;
    assert_ne!(s1, s2);

    let run_chain = |seed: u64| -> String {
        let mut vm = RegVm::new(JsPolicy::browser_default());
        vm.install_web_apis();
        let src = format!(
            r#"
            function BaseCtor() {{}}
            BaseCtor.allocate = function(a, b) {{
                return this.seed + a * b;
            }};
            BaseCtor.staticConst = {seed} + 5;
            Object.defineProperty(BaseCtor, "dynAcc", {{
                get: function() {{ return this.seed + 11; }}
            }});

            function SubCtor() {{}}
            SubCtor.seed = {seed};
            Object.setPrototypeOf(SubCtor, BaseCtor);

            const byApply = SubCtor.allocate.apply(SubCtor, [3, 7]);
            const byCall = SubCtor.allocate(4, 5);
            const byProp = SubCtor.staticConst;
            const byAcc = SubCtor.dynAcc;

            class SuperCls {{
                static compute(x) {{ return x + {seed}; }}
                static get label() {{ return "lbl_" + {seed}; }}
            }}
            function ChildFn() {{}}
            Object.setPrototypeOf(ChildFn, SuperCls);
            const clsMethod = ChildFn.compute(19);
            const clsGetter = ChildFn.label;
            const clsPropFn = typeof ChildFn.compute;

            function LeafFn() {{ return {seed}; }}
            Object.setPrototypeOf(LeafFn, Function.prototype);
            const sealedMiss = String(LeafFn.allocate);
            const fnApplyOk = typeof LeafFn.apply === "function" && LeafFn() === {seed};

            [
                byApply, byCall, byProp, byAcc,
                clsMethod, clsGetter, clsPropFn,
                sealedMiss, fnApplyOk
            ].join("|")
            "#
        );
        let out = eval_str(&mut vm, &src).expect("callable proto chain must succeed");
        let expected = format!(
            "{}|{}|{}|{}|{}|lbl_{}|function|undefined|true",
            seed + 21,
            seed + 20,
            seed + 5,
            seed + 11,
            seed + 19,
            seed
        );
        assert_eq!(out, expected);
        out
    };

    let out1 = run_chain(s1);
    let out2 = run_chain(s2);
    assert_ne!(out1, out2, "counterfactual callable inheritance must diverge");
}

#[test]
fn law3_rust_reentry_depth_bounded_trap_and_recovery() {
    let mut rng = 0x9E37_79B9_7F4A_7C15u64;
    let s1 = (splitmix64(&mut rng) % 400) + 11;
    let s2 = (splitmix64(&mut rng) % 400) + 500;
    assert_ne!(s1, s2);

    let run_bounded = |seed: u64| -> (String, String) {
        let mut vm = RegVm::new(JsPolicy::browser_default());
        vm.install_web_apis();
        let shallow_src = format!(
            r#"
            function dive(n, acc) {{
                if (n <= 0) {{ return acc; }}
                return [n].map(function(v) {{
                    return dive(v - 1, acc + v);
                }})[0];
            }}
            String(dive(24, {seed}))
            "#
        );
        let shallow = eval_str(&mut vm, &shallow_src).expect("depth 24 must succeed");

        let deep_src = r#"
            function deepDive(n) {
                if (n <= 0) { return 0; }
                return [n].map(function(v) { return deepDive(v - 1); })[0];
            }
            deepDive(160);
        "#;
        let trap_map = vm.eval_ts(deep_src);
        assert_eq!(trap_map, Err(JsTrap::CallDepthExceeded));

        let getter_src = r#"
            const loopObj = {};
            Object.defineProperty(loopObj, "selfProp", {
                get: function() { return loopObj.selfProp; }
            });
            loopObj.selfProp;
        "#;
        let trap_getter = vm.eval_ts(getter_src);
        assert_eq!(trap_getter, Err(JsTrap::CallDepthExceeded));

        let rec_src = format!(
            "String([{seed}].map(function(v) {{ return v + 7; }})[0])"
        );
        let recovered = eval_str(&mut vm, &rec_src)
            .expect("vm must recover cleanly after CallDepthExceeded");
        assert_eq!(recovered, (seed + 7).to_string());
        (shallow, recovered)
    };

    let (sh1, rec1) = run_bounded(s1);
    let (sh2, rec2) = run_bounded(s2);
    assert_ne!(sh1, sh2);
    assert_ne!(rec1, rec2);
}

#[test]
fn law4_callable_instance_prototype_chain_freeze_counterfactual() {
    let mut rng = 0xD1B5_4A32_D192_ED03u64;
    let s1 = (splitmix64(&mut rng) % 700) + 29;
    let s2 = (splitmix64(&mut rng) % 700) + 800;
    assert_ne!(s1, s2);

    let run_factory = |seed: u64| -> String {
        let mut vm = RegVm::new(JsPolicy::browser_default());
        vm.install_web_apis();
        let src = format!(
            r#"
            const Factory = function(name) {{
                const proto = this.constructor.prototype;
                const impl = proto[name];
                const wrapper = function() {{
                    return impl.apply(wrapper, arguments);
                }};
                Object.setPrototypeOf(wrapper, proto);
                return wrapper;
            }};

            class Processor extends Factory {{
                constructor(tag) {{
                    super("run");
                    this.tag = tag;
                    this.frozen = false;
                }}
                get label() {{
                    return this.tag + ":" + this.frozen;
                }}
                run(delta) {{
                    return this.tag + "=" + delta;
                }}
                freeze() {{
                    this.frozen = true;
                    return this;
                }}
            }}

            class SubProcessor extends Processor {{
                extra(k) {{
                    return this.tag + "+" + k;
                }}
            }}

            const p = new Processor("p_{seed}").freeze();
            const pCall = p({seed} + 5);
            const pLabel = p.label;

            const sp = new SubProcessor("sp_{seed}").freeze();
            const spExtra = sp.extra(3);
            const spCall = sp(11);
            const spLabel = sp.label;

            [
                typeof p, p.frozen, pCall, pLabel,
                typeof sp, sp.frozen, spExtra, spCall, spLabel
            ].join("|")
            "#
        );
        let out = eval_str(&mut vm, &src).expect("callable subclass freeze must succeed");
        let expected = format!(
            "function|true|p_{0}={1}|p_{0}:true|function|true|sp_{0}+3|sp_{0}=11|sp_{0}:true",
            seed,
            seed + 5
        );
        assert_eq!(out, expected);
        out
    };

    let o1 = run_factory(s1);
    let o2 = run_factory(s2);
    assert_ne!(o1, o2, "counterfactual callable prototype instances must diverge");
}

#[test]
fn law5_element_closest_and_matches_direct_selector_counterfactual() {
    let mut rng = 0x94D0_49BB_1331_11EBu64;
    let s1 = (splitmix64(&mut rng) % 400) + 10;
    let s2 = (splitmix64(&mut rng) % 400) + 500;
    assert_ne!(s1, s2);

    let run_dom = |seed: u64| -> String {
        let mut vm = RegVm::new(JsPolicy::browser_default());
        vm.install_web_apis();
        let mut doc = parse_html_sanitized("<!doctype html><html><body></body></html>");
        let src = format!(
            r#"
            const root = document.createElement("div");
            root.className = "root";
            for (let i = 0; i < 400; i++) {{
                const sec = document.createElement("section");
                sec.setAttribute("data-grp", "g_" + ({seed} + (i % 7)));
                const card = document.createElement("div");
                card.className = "card";
                const leaf = document.createElement("span");
                leaf.className = "leaf";
                leaf.id = "leaf_" + i;
                card.appendChild(leaf);
                sec.appendChild(card);
                root.appendChild(sec);
            }}
            document.body.appendChild(root);

            let hitCard = 0;
            let hitGrp = 0;
            let hitMiss = 0;
            let hitMatch = 0;
            const targetGrp = "section[data-grp='g_{seed}']";
            const leaves = root.querySelectorAll("span.leaf");
            for (let i = 0; i < leaves.length; i++) {{
                const el = leaves[i];
                if (el.closest(".card") !== null) hitCard++;
                if (el.closest(targetGrp) !== null) hitGrp++;
                if (el.closest(".nonexistent") === null) hitMiss++;
                if (el.matches("span.leaf") && !el.matches(".other")) hitMatch++;
            }}
            const firstHit = leaves[0].closest(targetGrp).getAttribute("data-grp");
            [leaves.length, hitCard, hitGrp, hitMiss, hitMatch, firstHit].join("|")
            "#
        );
        let w = vm
            .eval_ts_with_doc(&src, Some(&mut doc))
            .expect("closest/matches selector sweep must succeed");
        let out = vm.format_word(w);
        let expected = format!("400|400|58|400|400|g_{seed}");
        assert_eq!(out, expected);
        out
    };

    let d1 = run_dom(s1);
    let d2 = run_dom(s2);
    assert_ne!(d1, d2, "counterfactual closest/matches DOM queries must diverge");
}
