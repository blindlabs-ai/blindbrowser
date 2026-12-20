//! WHATWG DOM Sec 6.1 `NodeIterator` filter + singleton WebIDL brand counterfactual laws (`H14`).

use blindbrowser::agent_dom::BrowserTab;
use blindbrowser::{JsPolicy, JsVal};

fn splitmix64_next(state: &mut u64) -> u64 {
    *state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

fn new_tab() -> BrowserTab {
    let mut tab = BrowserTab::new(1280, 720);
    let pol = JsPolicy::browser_default();
    let html = "<!doctype html><html><body><div id='r'><span id='p'><b id='c'></b></span><i id='s'></i></div></body></html>";
    tab.load_page("https://wpt.test/", html, "", pol).expect("load html");
    tab
}

#[test]
fn node_iterator_filter_accept_reject_skip_counterfactual_law() {
    let mut tab = new_tab();
    let mut rng = 0x51A7_2026_1401_0001u64;
    for _ in 0..4 {
        let tag_a = format!("k{:x}", splitmix64_next(&mut rng) & 0xFFFF);
        let tag_b = format!("m{:x}", splitmix64_next(&mut rng) & 0xFFFF);
        let js = format!(
            r#"(() => {{
                const r = document.createElement("div");
                r.id = "r_{tag_a}";
                const p = document.createElement("section");
                p.id = "p_{tag_a}";
                const c = document.createElement("b");
                c.id = "c_{tag_b}";
                const s = document.createElement("i");
                s.id = "s_{tag_b}";
                p.appendChild(c);
                r.appendChild(p);
                r.appendChild(s);
                document.body.appendChild(r);

                const collect = (ni, dir) => {{
                    const out = [];
                    let n;
                    while ((n = dir ? ni.nextNode() : ni.previousNode()) !== null) {{
                        out.push(n.id);
                    }}
                    return out.join(",");
                }};

                const all = collect(document.createNodeIterator(r, NodeFilter.SHOW_ELEMENT, () => NodeFilter.FILTER_ACCEPT), true);
                const none = collect(document.createNodeIterator(r, NodeFilter.SHOW_ELEMENT, () => NodeFilter.FILTER_REJECT), true);
                const noneFalse = collect(document.createNodeIterator(r, NodeFilter.SHOW_ELEMENT, () => false), true);
                const noneUndef = collect(document.createNodeIterator(r, NodeFilter.SHOW_ELEMENT, () => undefined), true);

                // NodeIterator: FILTER_REJECT on parent STILL traverses child!
                const niRej = document.createNodeIterator(r, NodeFilter.SHOW_ELEMENT, (n) => {{
                    return n === p ? NodeFilter.FILTER_REJECT : NodeFilter.FILTER_ACCEPT;
                }});
                const rejFwd = collect(niRej, true);
                const rejRev = collect(niRej, false);

                // NodeIterator: FILTER_SKIP on parent behaves identically.
                const niSkip = document.createNodeIterator(r, NodeFilter.SHOW_ELEMENT, (n) => {{
                    return n === p ? NodeFilter.FILTER_SKIP : NodeFilter.FILTER_ACCEPT;
                }});
                const skipFwd = collect(niSkip, true);
                const skipRev = collect(niSkip, false);

                // TreeWalker contrast: FILTER_REJECT on parent PRUNES child.
                const twRej = document.createTreeWalker(r, NodeFilter.SHOW_ELEMENT, (n) => {{
                    return n === p ? NodeFilter.FILTER_REJECT : NodeFilter.FILTER_ACCEPT;
                }});
                const twOut = [];
                let tn;
                while ((tn = twRej.nextNode()) !== null) twOut.push(tn.id);
                const twStr = twOut.join(",");

                // Object filter with own acceptNode + `this` binding.
                const ownObj = {{
                    target: c,
                    acceptNode(n) {{ return n === this.target ? NodeFilter.FILTER_ACCEPT : NodeFilter.FILTER_REJECT; }}
                }};
                const ownHit = collect(document.createNodeIterator(r, NodeFilter.SHOW_ELEMENT, ownObj), true);

                // Object filter with prototype-inherited acceptNode.
                const proto = {{
                    acceptNode(n) {{ return n === this.target ? NodeFilter.FILTER_ACCEPT : NodeFilter.FILTER_SKIP; }}
                }};
                const inhObj = Object.create(proto);
                inhObj.target = s;
                const inhHit = collect(document.createNodeIterator(r, NodeFilter.SHOW_ELEMENT, inhObj), true);

                // whatToShow === 0 must never call filter.
                let calledZero = 0;
                const zeroOut = collect(document.createNodeIterator(r, 0, () => {{ calledZero++; return 1; }}), true);

                r.remove();
                return JSON.stringify({{
                    okAll: all === "r_{tag_a},p_{tag_a},c_{tag_b},s_{tag_b}",
                    okNone: none === "" && noneFalse === "" && noneUndef === "",
                    okRej: rejFwd === "r_{tag_a},c_{tag_b},s_{tag_b}" && rejRev === "s_{tag_b},c_{tag_b},r_{tag_a}",
                    okSkip: skipFwd === "r_{tag_a},c_{tag_b},s_{tag_b}" && skipRev === "s_{tag_b},c_{tag_b},r_{tag_a}",
                    okTwContrast: twStr === "s_{tag_b}",
                    okObj: ownHit === "c_{tag_b}" && inhHit === "s_{tag_b}",
                    okZero: zeroOut === "" && calledZero === 0
                }});
            }})()"#
        );
        assert_eq!(
            tab.eval_zerojs(&js),
            Ok(JsVal::Str(
                r#"{"okAll":true,"okNone":true,"okRej":true,"okSkip":true,"okTwContrast":true,"okObj":true,"okZero":true}"#
                    .to_string()
            )),
            "node iterator filter law failed"
        );
    }
}

#[test]
fn node_iterator_filter_errors_and_reentrancy_law() {
    let mut tab = new_tab();
    let mut rng = 0x51A7_2026_1401_0002u64;
    let tok = format!("err_{:x}", splitmix64_next(&mut rng) & 0xFFFF);
    let js = format!(
        r#"(() => {{
            const r = document.getElementById("r");
            const p = document.getElementById("p");

            // Throwing filter propagates and clears active flag so later calls work.
            let boom = true;
            const niThrow = document.createNodeIterator(r, NodeFilter.SHOW_ELEMENT, (n) => {{
                if (boom && n === p) throw new Error("{tok}");
                return NodeFilter.FILTER_ACCEPT;
            }});
            const first = niThrow.nextNode();
            let caughtMsg = "";
            try {{
                niThrow.nextNode();
            }} catch (e) {{
                caughtMsg = String(e && e.message || e);
            }}
            boom = false;
            const recovered = niThrow.nextNode();

            // Recursive re-entry throws InvalidStateError and clears active flag afterward.
            let reentered = false;
            let reenterErr = "";
            let niRec = null;
            niRec = document.createNodeIterator(r, NodeFilter.SHOW_ELEMENT, (n) => {{
                if (!reentered && n === p) {{
                    reentered = true;
                    try {{
                        niRec.nextNode();
                    }} catch (e) {{
                        reenterErr = e && e.name ? e.name : String(e);
                    }}
                }}
                return NodeFilter.FILTER_ACCEPT;
            }});
            niRec.nextNode();
            const afterRec = niRec.nextNode();

            // Object filter without callable acceptNode throws TypeError.
            let missingErr = false;
            try {{
                document.createNodeIterator(r, NodeFilter.SHOW_ELEMENT, {{}}).nextNode();
            }} catch (e) {{
                missingErr = e instanceof TypeError;
            }}
            let badCbErr = false;
            try {{
                document.createNodeIterator(r, NodeFilter.SHOW_ELEMENT, {{ acceptNode: 42 }}).nextNode();
            }} catch (e) {{
                badCbErr = e instanceof TypeError;
            }}

            return JSON.stringify({{
                okThrow: first === r && caughtMsg.includes("{tok}") && recovered === p,
                okReenter: reenterErr === "InvalidStateError" && afterRec === p,
                okBadObj: missingErr && badCbErr
            }});
        }})()"#
    );
    assert_eq!(
        tab.eval_zerojs(&js),
        Ok(JsVal::Str(
            r#"{"okThrow":true,"okReenter":true,"okBadObj":true}"#.to_string()
        ))
    );
}

#[test]
fn performance_and_singleton_brand_check_counterfactual_law() {
    let mut tab = new_tab();
    let mut rng = 0x51A7_2026_1401_0003u64;
    let key = format!("sk_{:x}", splitmix64_next(&mut rng) & 0xFFFF);
    let val = format!("sv_{:x}", splitmix64_next(&mut rng) & 0xFFFF);
    let js = format!(
        r#"(() => {{
            const hasPerfCtor = typeof Performance === "function";
            const protoNow = Object.getPrototypeOf(performance).now;
            const nowFn = hasPerfCtor ? Performance.prototype.now : protoNow;
            const t1 = nowFn.call(performance);
            const t2 = nowFn.call(performance);
            const okPerf = typeof t1 === "number" && Number.isFinite(t1) && t1 >= 0 && t2 >= t1;

            const throwsTypeError = (fn) => {{
                try {{
                    fn();
                    return false;
                }} catch (e) {{
                    return e instanceof TypeError;
                }}
            }};

            const rejObj = throwsTypeError(() => nowFn.call({{}}));
            const rejNull = throwsTypeError(() => nowFn.call(null));
            const rejUndef = throwsTypeError(() => nowFn.call(undefined));
            const rejCtor = hasPerfCtor ? throwsTypeError(() => Performance.prototype.now.call(Performance)) : false;
            const rejOther = throwsTypeError(() => nowFn.call(localStorage));

            localStorage.setItem("{key}", "{val}");
            const stGet = Storage.prototype.getItem.call(localStorage, "{key}");
            const stRej = throwsTypeError(() => Storage.prototype.getItem.call({{}}, "{key}"));
            localStorage.removeItem("{key}");

            return JSON.stringify({{
                hasPerfCtor,
                okPerf,
                rejObj,
                rejNull,
                rejUndef,
                rejCtor,
                rejOther,
                okStorage: stGet === "{val}" && stRej
            }});
        }})()"#
    );
    assert_eq!(
        tab.eval_zerojs(&js),
        Ok(JsVal::Str(
            r#"{"hasPerfCtor":true,"okPerf":true,"rejObj":true,"rejNull":true,"rejUndef":true,"rejCtor":true,"rejOther":true,"okStorage":true}"#
                .to_string()
        ))
    );
}
