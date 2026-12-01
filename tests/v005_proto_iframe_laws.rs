use blindbrowser::html_dom::parse_html_sanitized;
use blindbrowser::reg_vm::RegVm;
use blindbrowser::{BrowserTab, JsPolicy, JsTrap};

fn assert_js_law(with_web_apis: bool, src: &str, bad: &str, expected: &str) {
    let mut vm = RegVm::new(JsPolicy::default());
    assert_eq!(
        vm.heap_len(),
        0,
        "RegVm::new(JsPolicy::default()) must keep zero startup heap allocations"
    );
    if with_web_apis {
        vm.install_web_apis();
    }
    let word = vm.eval_ts(src).expect("JS law must evaluate");
    let got = vm.format_word(word);
    assert_ne!(got, bad);
    assert_eq!(got, expected);
}

#[test]
fn canonical_object_prototype_root_and_redux_is_plain_object_laws() {
    assert_js_law(
        true,
        r#"
            function isPlainObject(obj) {
                if (typeof obj !== "object" || obj === null) return false;
                let proto = obj;
                while (Object.getPrototypeOf(proto) !== null) {
                    proto = Object.getPrototypeOf(proto);
                }
                return Object.getPrototypeOf(obj) === proto;
            }
            function Foo() {}
            const plain = {};
            const nulled = Object.create(null);
            const reset = {};
            Object.setPrototypeOf(reset, null);
            [
                Object.getPrototypeOf(plain) === Object.prototype,
                Object.getPrototypeOf(Object.prototype) === null,
                Object.getPrototypeOf(nulled) === null,
                Object.getPrototypeOf(reset) === null,
                Object.getPrototypeOf(Array.prototype) === Object.prototype,
                Object.prototype.isPrototypeOf(plain),
                Object.prototype.isPrototypeOf([]),
                Object.prototype.isPrototypeOf(nulled),
                Object.prototype.isPrototypeOf(reset),
                Object.prototype.isPrototypeOf(Object.prototype),
                Object.prototype.isPrototypeOf(42),
                isPlainObject(plain),
                isPlainObject(nulled),
                isPlainObject(new Foo())
            ].join("|")
        "#,
        "false|true|true|true|false|false|false|false|false|false|false|false|false|false",
        "true|true|true|true|true|true|true|false|false|false|false|true|false|false",
    );
}

#[test]
fn define_property_prototype_non_writable_preserves_ctor_prototype_law() {
    assert_js_law(
        false,
        r#"
            var Box = (function() {
                function Box(v) {
                    if (!(this instanceof Box)) {
                        throw new TypeError("Cannot call a class as a function");
                    }
                    this.v = v;
                }
                Object.defineProperty(Box, "prototype", { writable: false });
                return Box;
            })();
            var origProto = Box.prototype;
            Box.prototype = { hijacked: true };
            var b = new Box(42);
            var threw = false;
            try {
                Box(7);
            } catch (e) {
                threw = e instanceof TypeError;
            }
            [
                b instanceof Box,
                b.v === 42,
                Object.getPrototypeOf(b) === origProto,
                Box.prototype === origProto,
                threw
            ].join("|")
        "#,
        "false|true|false|false|true",
        "true|true|true|true|true",
    );
}

#[test]
fn string_utf16_relational_cmp_and_sloppy_this_laws() {
    assert_js_law(
        true,
        r#"
            function getThis() { return this; }
            const holder = {
                v: 9,
                readArrow() {
                    return (() => this.v)();
                }
            };
            [
                "u" > typeof ({}),
                "u" > typeof undefined,
                "a" < "b",
                "10" < "2",
                "b" <= "a",
                "ab" >= "aa",
                getThis() === window,
                getThis() === globalThis,
                holder.readArrow() === 9
            ].join("|")
        "#,
        "false|false|false|false|false|false|false|false|true",
        "true|false|true|true|false|true|true|true|true",
    );
}

#[test]
fn inert_iframe_element_preserves_security_locks_counterfactually() {
    let sanitized = parse_html_sanitized(
        "<div id='ok'>hello</div><iframe src='https://evil.test/static.html'></iframe>",
    );
    assert!(
        sanitized.query_selector("iframe").is_none(),
        "static HTML <iframe> must remain stripped by HTML sanitizer"
    );

    let mut tab = BrowserTab::new(1024, 768);
    let _ = tab.load_page(
        "https://app.example.test/",
        "<!doctype html><html><body><div id='root'>ok</div></body></html>",
        "",
        JsPolicy::default(),
    );

    let obj_res = tab.eval_zerojs(r#"document.createElement("object")"#);
    assert!(
        matches!(obj_res, Err(JsTrap::TypeError(_))),
        "document.createElement('object') must remain blocked: {obj_res:?}"
    );
    let embed_res = tab.eval_zerojs(r#"document.createElement("embed")"#);
    assert!(
        matches!(embed_res, Err(JsTrap::TypeError(_))),
        "document.createElement('embed') must remain blocked: {embed_res:?}"
    );

    let mut vm = RegVm::new(JsPolicy::default());
    vm.install_web_apis();
    let mut doc = parse_html_sanitized("<body><div id='host'></div></body>");
    let iframe_out = vm
        .eval_ts_with_doc(
            r#"
            const f = document.createElement("iframe");
            f.style.display = "none";
            f.src = "https://evil.test/sub.html";
            f.srcdoc = "<script>globalThis.__subframe_pwn = 1;</script>";
            f.sandbox = "allow-scripts";
            f.width = "320";
            f.height = "180";
            f.frameBorder = "0";
            f.allow = "autoplay";
            f.loading = "lazy";
            f.referrerPolicy = "no-referrer";
            document.body.appendChild(f);
            [
                f.tagName,
                f instanceof HTMLElement,
                f.contentWindow === null,
                f.contentDocument === null,
                f.src,
                f.srcdoc === "",
                f.sandbox,
                f.width,
                f.height,
                f.frameBorder,
                f.allow,
                f.loading,
                f.referrerPolicy,
                globalThis.__subframe_pwn === undefined
            ].join("|")
            "#,
            Some(&mut doc),
        )
        .expect("inert iframe creation and reflection must succeed");

    let text = vm.format_word(iframe_out);
    assert_ne!(text, "");
    assert_eq!(
        text,
        "IFRAME|true|true|true|https://evil.test/sub.html|true|allow-scripts|320|180|0|autoplay|lazy|no-referrer|true"
    );
    assert!(
        doc.query_selector("iframe").is_some(),
        "JS-created inert iframe element should reside in DOM safely"
    );
}
