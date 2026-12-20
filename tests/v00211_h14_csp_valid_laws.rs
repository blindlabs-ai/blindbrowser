//! v0.0.2.11 Lane 2 laws: W3C CSP3 `SecurityPolicyViolationEvent` and WHATWG HTML
//! Sec. 4.10.15.3 form-control `.validity` (`ValidityState`) branded platform accessors.

use blindbrowser::agent_dom::BrowserTab;
use blindbrowser::{JsPolicy, JsVal};

struct SplitMix64(u64);

impl SplitMix64 {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
}

fn new_tab(html: &str) -> BrowserTab {
    let mut tab = BrowserTab::new(1280, 720);
    tab.set_cooperative_event_loop(true);
    let mut pol = JsPolicy::browser_default();
    pol.max_fuel = 10_000_000;
    tab.load_page("https://wpt.test/h14_cv.html", html, "", pol.clone())
        .expect("load html");
    tab.vm_mut().policy = pol;
    tab
}

#[test]
fn csp_violation_event_inheritance_defaults_and_call_without_new_law() {
    let mut tab = new_tab("<!doctype html><html><body></body></html>");
    let res = tab.eval_zerojs(
        r#"
        (() => {
          const exposed = window.SecurityPolicyViolationEvent === SecurityPolicyViolationEvent
            && globalThis.SecurityPolicyViolationEvent === SecurityPolicyViolationEvent;
          const protoOk = Object.getPrototypeOf(SecurityPolicyViolationEvent.prototype)
            === Event.prototype;
          const ev = new SecurityPolicyViolationEvent("securitypolicyviolation");
          const instOk = (ev instanceof Event) && (ev instanceof SecurityPolicyViolationEvent);
          const defaultsOk = ev.type === "securitypolicyviolation"
            && ev.bubbles === false
            && ev.cancelable === false
            && ev.composed === false
            && ev.isTrusted === false
            && ev.documentURI === ""
            && ev.referrer === ""
            && ev.blockedURI === ""
            && ev.effectiveDirective === ""
            && ev.violatedDirective === ""
            && ev.originalPolicy === ""
            && ev.sourceFile === ""
            && ev.sample === ""
            && ev.disposition === "enforce"
            && ev.statusCode === 0
            && ev.lineNumber === 0
            && ev.columnNumber === 0;
          let noNewTypeErr = false;
          try {
            SecurityPolicyViolationEvent("securitypolicyviolation");
          } catch (e) {
            noNewTypeErr = e instanceof TypeError;
          }
          const cancelEv = new SecurityPolicyViolationEvent("securitypolicyviolation", {
            cancelable: true,
            bubbles: true,
            composed: true,
          });
          cancelEv.preventDefault();
          const eventBehaviorOk = cancelEv.bubbles === true
            && cancelEv.composed === true
            && cancelEv.defaultPrevented === true;
          return exposed && protoOk && instOk && defaultsOk && noNewTypeErr && eventBehaviorOk;
        })()
        "#,
    );
    assert_eq!(res, Ok(JsVal::Bool(true)), "CSP event base law: {res:?}");
}

#[test]
fn csp_violation_event_splitmix64_counterfactual_fields_law() {
    let mut tab = new_tab("<!doctype html><html><body></body></html>");
    let mut rng = SplitMix64(0xC590_3102_0000_0014);
    for i in 0..32u32 {
        let a = rng.next();
        let b = rng.next();
        let disp_a = if (a & 1) == 0 { "enforce" } else { "report" };
        let disp_b = if disp_a == "enforce" { "report" } else { "enforce" };
        let st_a = 200 + (a % 400);
        let st_b = 200 + ((b % 399) + u64::from(b % 399 == a % 400));
        let ln_a = 1 + (a >> 8) % 900;
        let ln_b = 1 + (b >> 8) % 900 + u64::from(((b >> 8) % 900) == ((a >> 8) % 900));
        let cn_a = 1 + (a >> 18) % 240;
        let cn_b = 1 + (b >> 18) % 240 + u64::from(((b >> 18) % 240) == ((a >> 18) % 240));
        let js = format!(
            r#"
            (() => {{
              const e1 = new SecurityPolicyViolationEvent("securitypolicyviolation", {{
                documentURI: "https://a-{i}.test/p/{a}",
                referrer: "https://ref-{i}.test/{a}",
                blockedURI: "https://cdn-{i}.test/{a}.js",
                effectiveDirective: "script-src-elem",
                violatedDirective: "script-src",
                originalPolicy: "default-src 'self'; script-src 'nonce-{a}'",
                sourceFile: "https://a-{i}.test/app-{a}.js",
                sample: "eval_{a}",
                disposition: "{disp_a}",
                statusCode: {st_a},
                lineNumber: {ln_a},
                columnNumber: {cn_a},
              }});
              const e2 = new SecurityPolicyViolationEvent("securitypolicyviolation", {{
                documentURI: "https://b-{i}.test/p/{b}",
                referrer: "https://ref-{i}.test/{b}",
                blockedURI: "https://cdn-{i}.test/{b}.js",
                effectiveDirective: "img-src",
                violatedDirective: "default-src",
                originalPolicy: "default-src 'none'; img-src 'self' #{b}",
                sourceFile: "https://b-{i}.test/app-{b}.js",
                sample: "img_{b}",
                disposition: "{disp_b}",
                statusCode: {st_b},
                lineNumber: {ln_b},
                columnNumber: {cn_b},
              }});
              return e1.documentURI === "https://a-{i}.test/p/{a}"
                && e1.referrer === "https://ref-{i}.test/{a}"
                && e1.blockedURI === "https://cdn-{i}.test/{a}.js"
                && e1.effectiveDirective === "script-src-elem"
                && e1.violatedDirective === "script-src"
                && e1.originalPolicy === "default-src 'self'; script-src 'nonce-{a}'"
                && e1.sourceFile === "https://a-{i}.test/app-{a}.js"
                && e1.sample === "eval_{a}"
                && e1.disposition === "{disp_a}"
                && e1.statusCode === {st_a}
                && e1.lineNumber === {ln_a}
                && e1.columnNumber === {cn_a}
                && e1.documentURI !== e2.documentURI
                && e1.blockedURI !== e2.blockedURI
                && e1.effectiveDirective !== e2.effectiveDirective
                && e1.violatedDirective !== e2.violatedDirective
                && e1.originalPolicy !== e2.originalPolicy
                && e1.sourceFile !== e2.sourceFile
                && e1.sample !== e2.sample
                && e1.disposition !== e2.disposition
                && e1.statusCode !== e2.statusCode
                && e1.lineNumber !== e2.lineNumber
                && e1.columnNumber !== e2.columnNumber;
            }})()
            "#
        );
        let res = tab.eval_zerojs(&js);
        assert_eq!(res, Ok(JsVal::Bool(true)), "CSP counterfactual iter {i}: {res:?}");
    }
}

#[test]
fn form_control_validity_brand_and_splitmix64_counterfactual_law() {
    let mut tab = new_tab("<!doctype html><html><body><div id='host'></div></body></html>");
    let base = tab.eval_zerojs(
        r#"
        (() => {
          const validGet = Object.getOwnPropertyDescriptor(ValidityState.prototype, "valid").get;
          const missGet = Object.getOwnPropertyDescriptor(ValidityState.prototype, "valueMissing").get;
          let illegalCtor = false;
          try { new ValidityState(); } catch (e) { illegalCtor = e instanceof TypeError; }
          const badReceivers = [{}, null, undefined, 42, "x", document.createElement("div")];
          let allRejected = true;
          for (const bad of badReceivers) {
            try {
              validGet.call(bad);
              allRejected = false;
            } catch (e) {
              if (!(e instanceof TypeError) || !String(e.message).includes("Illegal invocation")) {
                allRejected = false;
              }
            }
          }
          const nonFormOk = document.createElement("div").validity === undefined
            && document.createElement("span").validity === undefined;
          const flags = [
            "valueMissing", "typeMismatch", "patternMismatch", "tooLong", "tooShort",
            "rangeUnderflow", "rangeOverflow", "stepMismatch", "badInput", "customError",
          ];
          const tags = ["input", "select", "textarea", "button", "fieldset"];
          let tagsOk = true;
          for (const tag of tags) {
            const el = document.createElement(tag);
            const v = el.validity;
            if (!(v instanceof ValidityState)) tagsOk = false;
            if (validGet.call(v) !== true || v.valid !== true) tagsOk = false;
            if (missGet.call(v) !== false) tagsOk = false;
            for (const f of flags) {
              const fg = Object.getOwnPropertyDescriptor(ValidityState.prototype, f).get;
              if (fg.call(v) !== false || v[f] !== false) tagsOk = false;
            }
          }
          const reqInput = document.createElement("input");
          reqInput.setAttribute("required", "");
          const missBefore = validGet.call(reqInput.validity) === false
            && missGet.call(reqInput.validity) === true
            && reqInput.validity.valueMissing === true
            && reqInput.validity.valid === false;
          const inpDesc = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "validity");
          const inpGetterOk = !!inpDesc && typeof inpDesc.get === "function"
            && validGet.call(inpDesc.get.call(reqInput)) === false;
          reqInput.setAttribute("value", "ok");
          const validAfterVal = validGet.call(reqInput.validity) === true
            && missGet.call(reqInput.validity) === false;
          const disInput = document.createElement("input");
          disInput.setAttribute("required", "");
          disInput.setAttribute("disabled", "");
          const disOk = validGet.call(disInput.validity) === true
            && missGet.call(disInput.validity) === false;
          return window.ValidityState === ValidityState
            && illegalCtor && allRejected && nonFormOk && tagsOk
            && missBefore && inpGetterOk && validAfterVal && disOk;
        })()
        "#,
    );
    assert_eq!(base, Ok(JsVal::Bool(true)), "ValidityState base law: {base:?}");

    let mut rng = SplitMix64(0x9A11_D17E_0000_0014);
    let tags = ["input", "select", "textarea", "button", "fieldset"];
    for i in 0..40usize {
        let bits = rng.next();
        let tag = tags[(bits as usize) % tags.len()];
        let required = (bits & (1 << 8)) != 0;
        let disabled = (bits & (1 << 9)) != 0;
        let has_val = (bits & (1 << 10)) != 0;
        let val_str = if has_val {
            format!("v_{}", bits >> 16)
        } else {
            String::new()
        };
        let expect_missing =
            matches!(tag, "input" | "select" | "textarea") && required && !disabled && !has_val;
        let expect_valid = !expect_missing;
        let js = format!(
            r#"
            (() => {{
              const validGet = Object.getOwnPropertyDescriptor(ValidityState.prototype, "valid").get;
              const missGet = Object.getOwnPropertyDescriptor(ValidityState.prototype, "valueMissing").get;
              const el = document.createElement("{tag}");
              if ({required}) el.setAttribute("required", "");
              if ({disabled}) el.setAttribute("disabled", "");
              if ({has_val}) el.setAttribute("value", "{val_str}");
              const v = el.validity;
              return (v instanceof ValidityState)
                && validGet.call(v) === {expect_valid}
                && v.valid === {expect_valid}
                && missGet.call(v) === {expect_missing}
                && v.valueMissing === {expect_missing};
            }})()
            "#
        );
        let res = tab.eval_zerojs(&js);
        assert_eq!(
            res,
            Ok(JsVal::Bool(true)),
            "validity counterfactual iter {i} tag={tag} req={required} dis={disabled} val={has_val}: {res:?}"
        );
    }
}

#[test]
fn element_internals_validity_uses_branded_validity_state_law() {
    let mut tab = new_tab("<!doctype html><html><body></body></html>");
    let res = tab.eval_zerojs(
        r#"
        (() => {
          const validGet = Object.getOwnPropertyDescriptor(ValidityState.prototype, "valid").get;
          const missGet = Object.getOwnPropertyDescriptor(ValidityState.prototype, "valueMissing").get;
          const el = document.createElement("div");
          const ei = el.attachInternals();
          const beforeOk = (ei.validity instanceof ValidityState)
            && validGet.call(ei.validity) === true
            && missGet.call(ei.validity) === false;
          ei.setValidity({ valueMissing: true }, "required");
          const afterInvalid = validGet.call(ei.validity) === false
            && missGet.call(ei.validity) === true
            && ei.checkValidity() === false;
          ei.setValidity({});
          const afterClear = validGet.call(ei.validity) === true
            && missGet.call(ei.validity) === false
            && ei.checkValidity() === true;
          return beforeOk && afterInvalid && afterClear;
        })()
        "#,
    );
    assert_eq!(
        res,
        Ok(JsVal::Bool(true)),
        "ElementInternals ValidityState law: {res:?}"
    );
}
