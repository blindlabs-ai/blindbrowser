//! v0.0.2.11 Wave H20 Lane C1: WHATWG HTML Sec 4.10.21 Constraint Validation API laws.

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
    tab.load_page("https://wpt.test/h20_cv.html", html, "", pol.clone())
        .expect("load html");
    tab.vm_mut().policy = pol;
    tab
}

fn eval_bool(tab: &mut BrowserTab, js: &str) -> bool {
    match tab.eval_zerojs(js) {
        Ok(JsVal::Bool(b)) => b,
        other => panic!("expected Bool, got {other:?} for js:\n{js}"),
    }
}

#[test]
fn modernizr_forms2_email_url_counterfactual_law() {
    let mut tab = new_tab("<!doctype html><html><body></body></html>");
    let form_has_check = eval_bool(
        &mut tab,
        r#"typeof document.createElement("form").checkValidity === "function"
           && ("checkValidity" in document.createElement("form"))"#,
    );
    assert!(form_has_check);

    let bad_email = eval_bool(
        &mut tab,
        r#"(() => {
            const s = document.createElement("input");
            s.type = "email";
            s.value = ":)";
            return s.checkValidity() === false
                && s.reportValidity() === false
                && s.validity.typeMismatch === true
                && s.validity.valid === false
                && typeof s.validationMessage === "string"
                && s.validationMessage.length > 0;
        })()"#,
    );
    let good_email = eval_bool(
        &mut tab,
        r#"(() => {
            const s = document.createElement("input");
            s.type = "email";
            s.value = "a@b.com";
            return s.checkValidity() === true
                && s.reportValidity() === true
                && s.validity.typeMismatch === false
                && s.validity.valid === true
                && s.validationMessage === "";
        })()"#,
    );
    assert!(bad_email);
    assert!(good_email);
    assert_ne!(!bad_email, good_email);

    let bad_url = eval_bool(
        &mut tab,
        r#"(() => {
            const s = document.createElement("input");
            s.type = "url";
            s.value = ":)";
            return s.checkValidity() === false
                && s.validity.typeMismatch === true
                && s.validity.valid === false
                && s.validationMessage === "Please enter a URL.";
        })()"#,
    );
    let good_url = eval_bool(
        &mut tab,
        r#"(() => {
            const s = document.createElement("input");
            s.type = "url";
            s.value = "https://example.com/path";
            return s.checkValidity() === true
                && s.validity.typeMismatch === false
                && s.validity.valid === true
                && s.validationMessage === "";
        })()"#,
    );
    assert!(bad_url);
    assert!(good_url);

    let flip_email = tab.eval_zerojs(
        r#"(() => {
            const s = document.createElement("input");
            s.type = "email";
            s.value = ":)";
            return s.checkValidity();
        })()"#,
    );
    let flip_email_ok = tab.eval_zerojs(
        r#"(() => {
            const s = document.createElement("input");
            s.type = "email";
            s.value = "dev@blindlabs.org";
            return s.checkValidity();
        })()"#,
    );
    assert_ne!(flip_email, flip_email_ok);
    assert_eq!(flip_email, Ok(JsVal::Bool(false)));
    assert_eq!(flip_email_ok, Ok(JsVal::Bool(true)));
}

#[test]
fn custom_validity_set_and_clear_counterfactual_law() {
    let mut tab = new_tab("<!doctype html><html><body></body></html>");
    let before = tab.eval_zerojs(
        r#"(() => {
            const el = document.createElement("input");
            return el.checkValidity() === true
                && el.validity.customError === false
                && el.validationMessage === "";
        })()"#,
    );
    let invalid = tab.eval_zerojs(
        r#"(() => {
            const el = document.createElement("input");
            el.setCustomValidity("bad");
            return el.checkValidity() === false
                && el.reportValidity() === false
                && el.validity.customError === true
                && el.validity.valid === false
                && el.validationMessage === "bad";
        })()"#,
    );
    let cleared = tab.eval_zerojs(
        r#"(() => {
            const el = document.createElement("input");
            el.setCustomValidity("bad");
            const r1 = el.checkValidity();
            el.setCustomValidity("");
            const r2 = el.checkValidity();
            return r1 === false && r2 === true
                && el.validity.customError === false
                && el.validity.valid === true
                && el.validationMessage === "";
        })()"#,
    );
    assert_eq!(before, Ok(JsVal::Bool(true)));
    assert_eq!(invalid, Ok(JsVal::Bool(true)));
    assert_eq!(cleared, Ok(JsVal::Bool(true)));

    let custom_raw_bad = tab.eval_zerojs(
        r#"(() => {
            const el = document.createElement("textarea");
            el.setCustomValidity("nope");
            return el.checkValidity();
        })()"#,
    );
    let custom_raw_ok = tab.eval_zerojs(
        r#"(() => {
            const el = document.createElement("textarea");
            el.setCustomValidity("nope");
            el.setCustomValidity("");
            return el.checkValidity();
        })()"#,
    );
    assert_ne!(custom_raw_bad, custom_raw_ok);
    assert_eq!(custom_raw_bad, Ok(JsVal::Bool(false)));
    assert_eq!(custom_raw_ok, Ok(JsVal::Bool(true)));
}

#[test]
fn will_validate_barred_controls_and_object_output_law() {
    let mut tab = new_tab("<!doctype html><html><body></body></html>");
    let ok = eval_bool(
        &mut tab,
        r#"(() => {
            const barred = [
                ["fieldset", "", false],
                ["output", "", false],
                ["input", "hidden", false],
                ["input", "reset", false],
                ["input", "button", false],
                ["button", "button", false],
                ["button", "reset", false],
                ["button", "submit", true],
                ["input", "text", true],
                ["select", "", true],
                ["textarea", "", true],
            ];
            for (const [tag, ty, expectWv] of barred) {
                const el = document.createElement(tag);
                if (ty) el.setAttribute("type", ty);
                el.setCustomValidity("blocked");
                if (el.willValidate !== expectWv) return false;
                if (expectWv) {
                    if (el.checkValidity() !== false) return false;
                    if (el.validationMessage !== "blocked") return false;
                } else {
                    if (el.checkValidity() !== true) return false;
                    if (el.validity.valid !== true) return false;
                    if (el.validity.customError !== false) return false;
                    if (el.validationMessage !== "") return false;
                }
            }
            const ro = document.createElement("input");
            ro.setAttribute("readonly", "");
            ro.setAttribute("required", "");
            if (ro.willValidate !== false || ro.checkValidity() !== true) return false;
            const dis = document.createElement("input");
            dis.setAttribute("disabled", "");
            dis.setAttribute("required", "");
            if (dis.willValidate !== false || dis.checkValidity() !== true) return false;
            const dl = document.createElement("datalist");
            const dlin = document.createElement("input");
            dlin.setAttribute("required", "");
            dl.appendChild(dlin);
            if (dlin.willValidate !== false || dlin.checkValidity() !== true) return false;
            return true;
        })()"#,
    );
    assert!(ok);
}

#[test]
fn form_check_validity_and_constraints_counterfactual_law() {
    let mut tab = new_tab("<!doctype html><html><body></body></html>");
    let form_empty = tab.eval_zerojs(
        r#"(() => {
            const f = document.createElement("form");
            return f.checkValidity();
        })()"#,
    );
    let form_with_invalid = tab.eval_zerojs(
        r#"(() => {
            const f = document.createElement("form");
            const inp = document.createElement("input");
            inp.setAttribute("required", "");
            f.appendChild(inp);
            return f.checkValidity();
        })()"#,
    );
    assert_ne!(form_empty, form_with_invalid);
    assert_eq!(form_empty, Ok(JsVal::Bool(true)));
    assert_eq!(form_with_invalid, Ok(JsVal::Bool(false)));

    let all_constraints = eval_bool(
        &mut tab,
        r#"(() => {
            const f = document.createElement("form");
            const wrap = document.createElement("div");
            const req = document.createElement("input");
            req.setAttribute("required", "");
            wrap.appendChild(req);
            f.appendChild(wrap);
            if (f.checkValidity() !== false || f.reportValidity() !== false) return false;
            if (req.validity.valueMissing !== true || req.validationMessage === "") return false;
            req.value = "ok";
            if (f.checkValidity() !== true || f.reportValidity() !== true) return false;

            const cb = document.createElement("input");
            cb.type = "checkbox";
            cb.setAttribute("required", "");
            if (cb.validity.valueMissing !== true || cb.checkValidity() !== false) return false;
            cb.setAttribute("checked", "");
            if (cb.validity.valueMissing !== false || cb.checkValidity() !== true) return false;

            const num = document.createElement("input");
            num.type = "number";
            num.setAttribute("min", "5");
            num.setAttribute("max", "10");
            num.value = "abc";
            if (num.validity.badInput !== true || num.checkValidity() !== false) return false;
            num.value = "2";
            if (num.validity.rangeUnderflow !== true || num.checkValidity() !== false) return false;
            num.value = "12";
            if (num.validity.rangeOverflow !== true || num.checkValidity() !== false) return false;
            num.value = "7";
            if (num.validity.valid !== true || num.checkValidity() !== true) return false;

            const txt = document.createElement("input");
            txt.setAttribute("minlength", "3");
            txt.setAttribute("maxlength", "5");
            txt.value = "";
            if (txt.validity.tooShort !== false || txt.checkValidity() !== true) return false;
            txt.value = "ab";
            if (txt.validity.tooShort !== true || txt.checkValidity() !== false) return false;
            txt.value = "abcdef";
            if (txt.validity.tooLong !== true || txt.checkValidity() !== false) return false;
            txt.value = "abcd";
            if (txt.validity.valid !== true || txt.checkValidity() !== true) return false;

            const fs = document.createElement("fieldset");
            fs.setAttribute("disabled", "");
            const leg = document.createElement("legend");
            const inLeg = document.createElement("input");
            inLeg.setAttribute("required", "");
            leg.appendChild(inLeg);
            const inBody = document.createElement("input");
            inBody.setAttribute("required", "");
            fs.appendChild(leg);
            fs.appendChild(inBody);
            if (inLeg.willValidate !== true || inLeg.checkValidity() !== false) return false;
            if (inBody.willValidate !== false || inBody.checkValidity() !== true) return false;
            return true;
        })()"#,
    );
    assert!(all_constraints);
}

#[test]
fn splitmix64_email_url_range_counterfactual_law() {
    let mut tab = new_tab("<!doctype html><html><body></body></html>");
    let mut rng = SplitMix64(0x4832_305F_4341_4C31);
    for i in 0..48usize {
        let bits = rng.next();
        let mode = (bits as usize) % 3;
        let expect_valid = (bits & (1 << 8)) != 0;
        let expect_invalid = !expect_valid;
        let js = match mode {
            0 => {
                let val = if expect_valid {
                    format!("u{}@d{}.test", bits >> 16, (bits >> 8) & 0xff)
                } else if (bits & 1) == 0 {
                    format!("bad_{}_no_at", bits >> 16)
                } else {
                    format!("a@b@{}c", bits >> 24)
                };
                format!(
                    r#"(() => {{
                        const s = document.createElement("input");
                        s.type = "email";
                        s.value = "{val}";
                        return s.checkValidity() === {expect_valid}
                            && s.validity.typeMismatch === {expect_invalid}
                            && (s.validationMessage === "") === {expect_valid};
                    }})()"#
                )
            }
            1 => {
                let val = if expect_valid {
                    format!("https://h{}.example.test/p", bits >> 16)
                } else if (bits & 1) == 0 {
                    format!(":)//{}", bits >> 24)
                } else {
                    format!("http://")
                };
                format!(
                    r#"(() => {{
                        const s = document.createElement("input");
                        s.type = "url";
                        s.value = "{val}";
                        return s.checkValidity() === {expect_valid}
                            && s.validity.typeMismatch === {expect_invalid}
                            && (s.validationMessage === "") === {expect_valid};
                    }})()"#
                )
            }
            _ => {
                let min_v = ((bits >> 16) % 20) as i32;
                let max_v = min_v + 10 + (((bits >> 24) % 20) as i32);
                let val = if expect_valid {
                    min_v + 5
                } else if (bits & 1) == 0 {
                    min_v - 3
                } else {
                    max_v + 3
                };
                format!(
                    r#"(() => {{
                        const s = document.createElement("input");
                        s.type = "number";
                        s.setAttribute("min", "{min_v}");
                        s.setAttribute("max", "{max_v}");
                        s.value = "{val}";
                        return s.checkValidity() === {expect_valid}
                            && s.validity.valid === {expect_valid}
                            && (s.validationMessage === "") === {expect_valid};
                    }})()"#
                )
            }
        };
        let res = tab.eval_zerojs(&js);
        assert_eq!(
            res,
            Ok(JsVal::Bool(true)),
            "counterfactual iter {i} mode={mode} expect_valid={expect_valid}: {res:?}"
        );
    }
}
