//! Wave H18 Lane J2 counterfactual laws:
//! - CSSOM View `Element.prototype.checkVisibility(options)`
//! - `getComputedStyle` CSS Transitions/Animations + common initial values
//! - Strict separation between computed `CSSStyleDeclaration` and inline `el.style`

#![forbid(unsafe_code)]

use blindbrowser::html5_tree::parse_html5;
use blindbrowser::reg_vm::RegVm;
use blindbrowser::zero_js_ast::JsPolicy;

fn new_vm_and_doc(html: &str) -> (RegVm, blindbrowser::html_dom::Document) {
    let doc = parse_html5(html);
    let mut vm = RegVm::new(JsPolicy::default());
    vm.install_web_apis();
    (vm, doc)
}

#[test]
fn check_visibility_tree_display_and_options_counterfactuals() {
    let html = r#"<!doctype html><html><body>
        <div id="vis">ok</div>
        <div id="disp_none" style="display: none;">x</div>
        <div id="anc_none" style="display: none;"><span id="child_in_none">c</span></div>
        <div id="js_none">j</div>
        <div id="hid_attr" hidden>h</div>
        <div id="hid_override" hidden style="display: block;">ho</div>
        <template id="tmpl">t</template>
        <div id="contents" style="display: contents;"><span id="in_contents">ic</span></div>
        <div id="cv_hidden" style="content-visibility: hidden;"><span id="in_cv_hidden">ih</span></div>
        <div id="cv_auto" style="content-visibility: auto;"><span id="in_cv_auto">ia</span></div>
        <div id="op_zero" style="opacity: 0;"><span id="in_op_zero">io</span></div>
        <div id="op_pct" style="opacity: 0%;">p</div>
        <div id="vis_hid" style="visibility: hidden;"><span id="in_vis_hid">ivh</span><span id="in_vis_override" style="visibility: visible;">ivo</span></div>
        <div id="vis_col" style="visibility: collapse;">vc</div>
    </body></html>"#;
    let (mut vm, mut doc) = new_vm_and_doc(html);
    let out = vm
        .eval_ts_with_doc(
            r#"
            const detached = document.createElement("div");
            const vis = document.getElementById("vis");
            const dispNone = document.getElementById("disp_none");
            const childInNone = document.getElementById("child_in_none");
            const jsNone = document.getElementById("js_none");
            jsNone.style.display = "none";
            const hidAttr = document.getElementById("hid_attr");
            const hidOverride = document.getElementById("hid_override");
            const tmpl = document.getElementById("tmpl");
            const contents = document.getElementById("contents");
            const inContents = document.getElementById("in_contents");
            const cvHidden = document.getElementById("cv_hidden");
            const inCvHidden = document.getElementById("in_cv_hidden");
            const cvAuto = document.getElementById("cv_auto");
            const inCvAuto = document.getElementById("in_cv_auto");
            const opZero = document.getElementById("op_zero");
            const inOpZero = document.getElementById("in_op_zero");
            const opPct = document.getElementById("op_pct");
            const visHid = document.getElementById("vis_hid");
            const inVisHid = document.getElementById("in_vis_hid");
            const inVisOverride = document.getElementById("in_vis_override");
            const visCol = document.getElementById("vis_col");

            JSON.stringify({
                typeof_fn: typeof vis.checkVisibility,
                vis_default: vis.checkVisibility(),
                detached: detached.checkVisibility(),
                disp_none: dispNone.checkVisibility(),
                child_in_none: childInNone.checkVisibility(),
                js_none: jsNone.checkVisibility(),
                hid_attr: hidAttr.checkVisibility(),
                hid_override: hidOverride.checkVisibility(),
                tmpl: tmpl.checkVisibility(),
                contents_self: contents.checkVisibility(),
                in_contents: inContents.checkVisibility(),
                cv_hidden_self: cvHidden.checkVisibility(),
                in_cv_hidden: inCvHidden.checkVisibility(),
                cv_auto_self: cvAuto.checkVisibility({ contentVisibilityAuto: true }),
                in_cv_auto_off: inCvAuto.checkVisibility(),
                in_cv_auto_on: inCvAuto.checkVisibility({ contentVisibilityAuto: true }),
                op_zero_off: opZero.checkVisibility(),
                op_zero_check: opZero.checkVisibility({ checkOpacity: true }),
                op_zero_prop: opZero.checkVisibility({ opacityProperty: true }),
                in_op_zero_check: inOpZero.checkVisibility({ checkOpacity: true }),
                op_pct_check: opPct.checkVisibility({ opacityProperty: true }),
                vis_hid_off: visHid.checkVisibility(),
                vis_hid_check: visHid.checkVisibility({ checkVisibilityCSS: true }),
                vis_hid_prop: visHid.checkVisibility({ visibilityProperty: true }),
                in_vis_hid_prop: inVisHid.checkVisibility({ visibilityProperty: true }),
                in_vis_override_prop: inVisOverride.checkVisibility({ visibilityProperty: true }),
                vis_col_prop: visCol.checkVisibility({ visibilityProperty: true }),
                ariakit_guard: typeof vis.checkVisibility === "function"
                    ? vis.checkVisibility()
                    : false
            });
            "#,
            Some(&mut doc),
        )
        .expect("checkVisibility eval");
    let raw = vm.format_word(out);
    assert!(raw.contains(r#""typeof_fn":"function""#), "{raw}");
    assert!(raw.contains(r#""vis_default":true"#), "{raw}");
    assert!(raw.contains(r#""detached":false"#), "{raw}");
    assert!(raw.contains(r#""disp_none":false"#), "{raw}");
    assert!(raw.contains(r#""child_in_none":false"#), "{raw}");
    assert!(raw.contains(r#""js_none":false"#), "{raw}");
    assert!(raw.contains(r#""hid_attr":false"#), "{raw}");
    assert!(raw.contains(r#""hid_override":true"#), "{raw}");
    assert!(raw.contains(r#""tmpl":false"#), "{raw}");
    assert!(raw.contains(r#""contents_self":false"#), "{raw}");
    assert!(raw.contains(r#""in_contents":true"#), "{raw}");
    assert!(raw.contains(r#""cv_hidden_self":true"#), "{raw}");
    assert!(raw.contains(r#""in_cv_hidden":false"#), "{raw}");
    assert!(raw.contains(r#""cv_auto_self":true"#), "{raw}");
    assert!(raw.contains(r#""in_cv_auto_off":true"#), "{raw}");
    assert!(raw.contains(r#""in_cv_auto_on":false"#), "{raw}");
    assert!(raw.contains(r#""op_zero_off":true"#), "{raw}");
    assert!(raw.contains(r#""op_zero_check":false"#), "{raw}");
    assert!(raw.contains(r#""op_zero_prop":false"#), "{raw}");
    assert!(raw.contains(r#""in_op_zero_check":false"#), "{raw}");
    assert!(raw.contains(r#""op_pct_check":false"#), "{raw}");
    assert!(raw.contains(r#""vis_hid_off":true"#), "{raw}");
    assert!(raw.contains(r#""vis_hid_check":false"#), "{raw}");
    assert!(raw.contains(r#""vis_hid_prop":false"#), "{raw}");
    assert!(raw.contains(r#""in_vis_hid_prop":false"#), "{raw}");
    assert!(raw.contains(r#""in_vis_override_prop":true"#), "{raw}");
    assert!(raw.contains(r#""vis_col_prop":false"#), "{raw}");
    assert!(raw.contains(r#""ariakit_guard":true"#), "{raw}");
}

#[test]
fn computed_style_initial_values_and_inline_separation() {
    let html = r#"<!doctype html><html><body><div id="d"></div><span id="s"></span><template id="t"></template></body></html>"#;
    let (mut vm, mut doc) = new_vm_and_doc(html);
    let out = vm
        .eval_ts_with_doc(
            r#"
            const d = document.getElementById("d");
            const s = document.getElementById("s");
            const t = document.getElementById("t");
            const cs = getComputedStyle(d);
            const csWin = window.getComputedStyle(d);

            function v(prop, delay, dur) {
                const p = prop.split(",");
                const dl = delay.split(",");
                const dr = dur.split(",");
                return p.length + ":" + dl[0] + ":" + dr[0];
            }
            const ariakitRes = v(cs.transitionProperty, cs.transitionDelay, cs.transitionDuration)
                + "|" + v(cs.animationName, cs.animationDelay, cs.animationDuration);

            const pairs = [
                ["transitionProperty", "transition-property", "all"],
                ["transitionDuration", "transition-duration", "0s"],
                ["transitionDelay", "transition-delay", "0s"],
                ["transitionTimingFunction", "transition-timing-function", "ease"],
                ["transition", "transition", "all 0s ease 0s"],
                ["animationName", "animation-name", "none"],
                ["animationDuration", "animation-duration", "0s"],
                ["animationDelay", "animation-delay", "0s"],
                ["animationTimingFunction", "animation-timing-function", "ease"],
                ["animationIterationCount", "animation-iteration-count", "1"],
                ["animationDirection", "animation-direction", "normal"],
                ["animationFillMode", "animation-fill-mode", "none"],
                ["animationPlayState", "animation-play-state", "running"],
                ["animation", "animation", "none 0s ease 0s 1 normal none running"],
                ["visibility", "visibility", "visible"],
                ["opacity", "opacity", "1"],
                ["display", "display", "block"],
                ["position", "position", "static"],
                ["overflow", "overflow", "visible"],
                ["overflowX", "overflow-x", "visible"],
                ["overflowY", "overflow-y", "visible"],
                ["pointerEvents", "pointer-events", "auto"],
                ["boxSizing", "box-sizing", "content-box"],
                ["transform", "transform", "none"],
                ["zIndex", "z-index", "auto"],
                ["contentVisibility", "content-visibility", "visible"]
            ];

            let allMatch = true;
            const mismatches = [];
            for (const [camel, kebab, exp] of pairs) {
                const a = cs[camel];
                const b = cs.getPropertyValue(kebab);
                const c = csWin[camel];
                if (a !== exp || b !== exp || c !== exp) {
                    allMatch = false;
                    mismatches.push(camel + "=" + a + "/" + b + "/" + c + " vs " + exp);
                }
            }

            const inlineDur = d.style.transitionDuration;
            const inlineDurProp = d.style.getPropertyValue("transition-duration");
            const inlineAnim = d.style.animationName;
            const inlineCssText = d.style.cssText;

            // Computed style is read-only and must not mutate inline style
            cs.setProperty("opacity", "0");
            const opAfterReadonlySet = getComputedStyle(d).opacity + "|" + d.style.opacity;

            // Inline override propagates to getComputedStyle and clears back to initial value
            d.style.transitionDuration = "250ms";
            const overriddenDur = getComputedStyle(d).transitionDuration;
            d.style.transitionDuration = "";
            const restoredDur = getComputedStyle(d).transitionDuration;

            JSON.stringify({
                allMatch,
                mismatches,
                ariakitRes,
                splitZero: cs.transitionDuration.split(","),
                inlineDur,
                inlineDurProp,
                inlineAnim,
                inlineCssText,
                spanDisp: getComputedStyle(s).display,
                tmplDisp: getComputedStyle(t).display,
                opAfterReadonlySet,
                overriddenDur,
                restoredDur
            });
            "#,
            Some(&mut doc),
        )
        .expect("computed style eval");
    let raw = vm.format_word(out);
    assert!(raw.contains(r#""allMatch":true"#), "{raw}");
    assert!(raw.contains(r#""ariakitRes":"1:0s:0s|1:0s:0s""#), "{raw}");
    assert!(raw.contains(r#""splitZero":["0s"]"#), "{raw}");
    assert!(raw.contains(r#""inlineDur":"""#), "{raw}");
    assert!(raw.contains(r#""inlineDurProp":"""#), "{raw}");
    assert!(raw.contains(r#""inlineAnim":"""#), "{raw}");
    assert!(raw.contains(r#""inlineCssText":"""#), "{raw}");
    assert!(raw.contains(r#""spanDisp":"inline""#), "{raw}");
    assert!(raw.contains(r#""tmplDisp":"none""#), "{raw}");
    assert!(raw.contains(r#""opAfterReadonlySet":"1|""#), "{raw}");
    assert!(raw.contains(r#""overriddenDur":"250ms""#), "{raw}");
    assert!(raw.contains(r#""restoredDur":"0s""#), "{raw}");
}

fn splitmix64(state: &mut u64) -> u64 {
    *state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

#[test]
fn splitmix64_checkvis_and_computed_duration_commutator() {
    let mut seed: u64 = 0x5EED_C550_4182_0011;
    let mut vm = RegVm::new(JsPolicy::default());
    vm.install_web_apis();
    let mut doc = parse_html5(r#"<!doctype html><html><body><div id="root"></div></body></html>"#);
    for trial in 0..32u64 {
        let r = splitmix64(&mut seed);
        let hide_disp = (r & 1) == 1;
        let zero_op = ((r >> 1) & 1) == 1;
        let hide_vis = ((r >> 2) & 1) == 1;
        let dur_ms = (r >> 8) % 900 + 10;
        let disp_css = if hide_disp { "none" } else { "block" };
        let op_css = if zero_op { "0" } else { "0.75" };
        let vis_css = if hide_vis { "hidden" } else { "visible" };
        let script = format!(
            r#"
            (function() {{
                const root = document.getElementById("root");
                const el = document.createElement("div");
                el.setAttribute("style", "display: {disp_css}; opacity: {op_css}; visibility: {vis_css}; transition-duration: {dur_ms}ms;");
                root.appendChild(el);
                const plain = el.checkVisibility();
                const strict = el.checkVisibility({{ checkOpacity: true, checkVisibilityCSS: true }});
                const csDur = getComputedStyle(el).transitionDuration;
                const csDurProp = getComputedStyle(el).getPropertyValue("transition-duration");
                const unstyled = document.createElement("div");
                root.appendChild(unstyled);
                const csUn = getComputedStyle(unstyled).transitionDuration;
                const inUn = unstyled.style.transitionDuration;
                const det = document.createElement("div");
                const detVis = det.checkVisibility();
                return [plain, strict, csDur, csDurProp, csUn, inUn, detVis].join("|");
            }})()
            "#
        );
        let word = vm.eval_ts_with_doc(&script, Some(&mut doc)).expect("trial eval");
        let res = vm.format_word(word);
        let exp_plain = !hide_disp;
        let exp_strict = !hide_disp && !zero_op && !hide_vis;
        let exp_dur = format!("{dur_ms}ms");
        let expected = format!("{exp_plain}|{exp_strict}|{exp_dur}|{exp_dur}|0s||false");
        assert_eq!(res, expected, "trial {trial} r={r:#x}");
        assert_ne!("0s", "", "computed vs inline must differ");
    }
}
