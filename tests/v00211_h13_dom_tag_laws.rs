use blindbrowser::html_dom::parse_html_sanitized;
use blindbrowser::reg_vm::RegVm;
use blindbrowser::{JsPolicy, JsTrap};

struct SplitMix64 {
    state: u64,
}

impl SplitMix64 {
    fn new(seed: u64) -> Self {
        Self { state: seed }
    }

    fn next_u64(&mut self) -> u64 {
        self.state = self.state.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.state;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    fn gen_valid_tag(&mut self, force_underscore_start: bool) -> String {
        const START_ALPHA: &[u8] = b"abcdefghijklmnopqrstuvwxyz_";
        const NAME_CHARS: &[u8] = b"abcdefghijklmnopqrstuvwxyz0123456789-_";
        let first = if force_underscore_start {
            b'_'
        } else {
            START_ALPHA[(self.next_u64() as usize) % START_ALPHA.len()]
        };
        let extra_len = 1 + ((self.next_u64() as usize) % 14);
        let mut out = String::with_capacity(1 + extra_len);
        out.push(first as char);
        for _ in 0..extra_len {
            out.push(NAME_CHARS[(self.next_u64() as usize) % NAME_CHARS.len()] as char);
        }
        out
    }
}

fn eval_with_doc(src: &str) -> (Result<String, JsTrap>, blindbrowser::html_dom::Document) {
    let mut vm = RegVm::new(JsPolicy::default());
    vm.install_web_apis();
    let mut doc = parse_html_sanitized("<!doctype html><html><body><div id='root'></div></body></html>");
    let res = vm.eval_ts_with_doc(src, Some(&mut doc)).map(|w| vm.format_word(w));
    (res, doc)
}

#[test]
fn h13_underscore_name_start_char_and_classlist_work() {
    let (res, _doc) = eval_with_doc(
        r#"
        const u = document.createElement("_");
        const ux = document.createElement("_x");
        ux.classList.add("a");
        const uNS = document.createElementNS("http://www.w3.org/2000/svg", "_g_1-2");
        [
            u.tagName,
            ux.tagName,
            ux.classList.contains("a"),
            uNS.tagName,
            uNS.localName
        ].join("|")
        "#,
    );
    let got = res.expect("underscore-leading element creation must succeed");
    assert_eq!(got, "_|_X|true|_g_1-2|_g_1-2");
}

#[test]
fn h13_splitmix64_valid_xml_name_counterfactual() {
    let mut rng_a = SplitMix64::new(0x51A7_E0D1_C0DE_0001);
    let mut rng_b = SplitMix64::new(0x9E4B_21C7_FEED_0002);

    let mut seen_a = Vec::new();
    let mut seen_b = Vec::new();
    for i in 0..24 {
        let force_u = i % 2 == 0;
        let tag_a = rng_a.gen_valid_tag(force_u);
        let tag_b = rng_b.gen_valid_tag(force_u);
        assert_ne!(tag_a, tag_b, "distinct seeds must yield distinct tag names");
        let cls = format!("cls_{:x}", rng_a.next_u64() & 0xFFFF);

        let src_a = format!(
            r#"const e = document.createElement("{tag_a}"); e.classList.add("{cls}"); [e.tagName, e.classList.contains("{cls}")].join("|")"#
        );
        let src_b = format!(
            r#"const e = document.createElement("{tag_b}"); [e.tagName, e.classList.contains("{cls}")].join("|")"#
        );
        let (out_a, _) = eval_with_doc(&src_a);
        let (out_b, _) = eval_with_doc(&src_b);
        let exp_a = format!("{}|true", tag_a.to_ascii_uppercase());
        let exp_b = format!("{}|false", tag_b.to_ascii_uppercase());
        assert_eq!(out_a.expect("valid tag_a must succeed"), exp_a);
        assert_eq!(out_b.expect("valid tag_b must succeed"), exp_b);
        seen_a.push(tag_a);
        seen_b.push(tag_b);
    }
    assert_ne!(seen_a, seen_b);
}

#[test]
fn h13_invalid_and_blocked_tags_still_throw_type_error() {
    let mut rng = SplitMix64::new(0xBAD0_7A65_DEAD_BEEF);
    let overlong = format!("_{}", "a".repeat(128));
    let mut rejected = vec![
        "".to_string(),
        "1bad".to_string(),
        "-foo".to_string(),
        "a.b".to_string(),
        "<x>".to_string(),
        "a b".to_string(),
        "object".to_string(),
        "embed".to_string(),
        "applet".to_string(),
        "script".to_string(),
        "style".to_string(),
        "base".to_string(),
        "OBJECT".to_string(),
        "SCRIPT".to_string(),
        overlong,
    ];
    for _ in 0..8 {
        let d = (b'0' + ((rng.next_u64() as u8) % 10)) as char;
        rejected.push(format!("{d}x_{}", rng.next_u64() & 0xFF));
        rejected.push(format!("-x_{}", rng.next_u64() & 0xFF));
        rejected.push(format!("a.{}_{}", rng.next_u64() & 0xFF, d));
    }

    for bad in rejected {
        let src = format!(r#"document.createElement("{bad}")"#);
        let (res, _) = eval_with_doc(&src);
        assert!(
            matches!(res, Err(JsTrap::TypeError(ref msg)) if msg.contains("disallowed element tag")),
            "tag {bad:?} must throw disallowed element tag TypeError, got {res:?}"
        );
    }
}

#[test]
fn h13_iframe_stays_inert_while_static_iframe_stripped() {
    let stripped = parse_html_sanitized("<div>ok</div><iframe src='https://evil.test/'></iframe>");
    assert!(
        stripped.query_selector("iframe").is_none(),
        "static HTML <iframe> must remain stripped"
    );

    let (res, doc) = eval_with_doc(
        r#"
        const f = document.createElement("iframe");
        f.src = "https://evil.test/sub.html";
        f.srcdoc = "<script>globalThis.__pwn = 1;</script>";
        document.body.appendChild(f);
        [
            f.tagName,
            f.contentWindow === null,
            f.contentDocument === null,
            f.srcdoc === "",
            globalThis.__pwn === undefined
        ].join("|")
        "#,
    );
    assert_eq!(res.expect("inert iframe creation must succeed"), "IFRAME|true|true|true|true");
    assert!(doc.query_selector("iframe").is_some());
}
