//! SplitMix64 counterfactual laws for v0.0.2.6 Titzer Quotient 1:
//! 1. RFC 3986 Sec 5.2.4 `rfc3986_remove_dot_segments` + `canonicalize_http_url` idempotence.
//! 2. WHATWG non-special scheme base URLs (`new URL(rel, "x:/")`).
//! 3. `<script type="importmap">` bare specifier resolution across static & dynamic imports.

use std::sync::Arc;

use blindbrowser::dom::html_dom::ShadowMode;
use blindbrowser::js_policy::{check_egress_url, url_has_path_smuggling};
use blindbrowser::webapi::webapi_url::{
    canonicalize_http_url, parse_url_components, rfc3986_remove_dot_segments,
};
use blindbrowser::{
    parse_html5, BrowserTab, FetchHook, JsPolicy, JsTrap, JsVal, JsWord, NetCapability, NodeKind,
    RegVm,
};

pub const BLINDBROWSER_KERNEL_LAWS_SHA256: &str =
    "c269911da54d1a169a33e25351887874350eaeb557b893695c756f33c7f7c875";

fn splitmix64(state: &mut u64) -> u64 {
    *state = state.wrapping_add(0x9e37_79b9_7f4a_7c15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    z ^ (z >> 31)
}

fn gen_random_path(rng: &mut u64, seg_count: usize) -> String {
    let mut out = String::from("/");
    for i in 0..seg_count {
        let r = splitmix64(rng) % 10;
        let seg = match r {
            0 | 1 => "..".to_string(),
            2 | 3 => ".".to_string(),
            4 => "..x".to_string(),
            5 => ".well-known".to_string(),
            _ => format!("s{:x}", splitmix64(rng) & 0xffff),
        };
        if i > 0 {
            out.push('/');
        }
        out.push_str(&seg);
    }
    if (splitmix64(rng) & 1) == 0 {
        out.push('/');
    }
    out
}

fn has_dot_segment(path: &str) -> bool {
    path.split('/').any(|seg| seg == "." || seg == "..")
}

#[test]
fn rfc3986_dot_segments_idempotence_and_counterfactuals() {
    assert_eq!(rfc3986_remove_dot_segments("/a/b/c/./../../g"), "/a/g");
    assert_eq!(rfc3986_remove_dot_segments("mid/content=5/../6"), "mid/6");
    assert_eq!(rfc3986_remove_dot_segments("/../a"), "/a");
    assert_eq!(rfc3986_remove_dot_segments("/a/b/.."), "/a/");
    assert_eq!(rfc3986_remove_dot_segments("/a/b/."), "/a/b/");
    assert_eq!(
        rfc3986_remove_dot_segments("/_app/immutable/nodes/../chunks/CbxP9sp9.js"),
        "/_app/immutable/chunks/CbxP9sp9.js"
    );

    let mut rng = 0x51a7_2026_0001_0001u64;
    for _ in 0..512 {
        let n1 = (splitmix64(&mut rng) % 9) as usize + 2;
        let p1 = gen_random_path(&mut rng, n1);
        let c1 = rfc3986_remove_dot_segments(&p1);
        let c1_twice = rfc3986_remove_dot_segments(&c1);
        assert_eq!(c1, c1_twice, "idempotence failed for {p1}");
        assert!(!has_dot_segment(&c1), "residual dot segment in {c1} from {p1}");

        let tag_a = splitmix64(&mut rng) & 0xffff_ffff;
        let tag_b = tag_a ^ 0x1000_0001;
        let u1 = format!("https://crates.io/a/b/../{tag_a:08x}?k=../v#f/../1");
        let u2 = format!("https://crates.io/a/b/../{tag_b:08x}?k=../v#f/../1");
        let cu1 = canonicalize_http_url(&u1).expect("u1 valid");
        let cu2 = canonicalize_http_url(&u2).expect("u2 valid");
        assert_eq!(cu1, format!("https://crates.io/a/{tag_a:08x}?k=../v#f/../1"));
        assert_ne!(cu1, cu2, "counterfactual canonical URLs must stay distinct");
        assert_eq!(canonicalize_http_url(&cu1), Some(cu1));
    }

    assert!(canonicalize_http_url("https://example.com/a\nb").is_none());
    assert!(canonicalize_http_url("https://example.com/a\rb").is_none());
    assert!(canonicalize_http_url("https://example.com/a\0b").is_none());
    assert!(canonicalize_http_url("https://example.com\\a/b").is_none());
    assert!(canonicalize_http_url("javascript:alert(1)").is_none());
    assert!(canonicalize_http_url("file:///etc/passwd").is_none());
}

fn gen_scheme(rng: &mut u64) -> String {
    let first = (b'a' + (splitmix64(rng) % 26) as u8) as char;
    let extra = splitmix64(rng) & 0xffff;
    format!("{first}s+{extra:x}")
}

#[test]
fn whatwg_non_special_scheme_base_url_counterfactual() {
    let parsed = parse_url_components("foo/bar", Some("x:/")).expect("x:/ base");
    assert_eq!(parsed.protocol, "x:");
    assert_eq!(parsed.pathname, "/foo/bar");
    assert_eq!(parsed.href, "x:/foo/bar");
    assert_eq!(parsed.origin, "null");

    let dot_rel = parse_url_components("../leaf?q=1#h", Some("x:/a/b/c")).expect("x:/a/b/c");
    assert_eq!(dot_rel.href, "x:/a/leaf?q=1#h");

    assert!(parse_url_components("foo", Some("mailto:user@example.com")).is_err());
    assert!(parse_url_components("foo", Some("1bad:/")).is_err());

    let mut vm = RegVm::new(JsPolicy::default());
    vm.install_web_apis();
    let js_res = vm
        .eval_ts(r#"new URL("foo/bar", "x:/").href"#)
        .expect("JS new URL non-special base");
    assert_eq!(vm.format_word(js_res), "x:/foo/bar");

    let mut rng = 0x51a7_2026_0002_0002u64;
    for _ in 0..64 {
        let s1 = gen_scheme(&mut rng);
        let mut s2 = gen_scheme(&mut rng);
        if s1 == s2 {
            s2.push('z');
        }
        let seg = format!("p/{:x}/../q", splitmix64(&mut rng) & 0xffff);
        let r1 = vm
            .eval_ts(&format!(r#"new URL("{seg}", "{s1}:/").href"#))
            .expect("s1");
        let r2 = vm
            .eval_ts(&format!(r#"new URL("{seg}", "{s2}:/").href"#))
            .expect("s2");
        let v1 = vm.format_word(r1);
        let v2 = vm.format_word(r2);
        assert_ne!(v1, v2, "counterfactual schemes must yield distinct hrefs");
        assert_eq!(v1, format!("{s1}:/p/q"));
        assert_eq!(v2, format!("{s2}:/p/q"));
    }
}

fn eval_importmap_variant(react_tag: &str, chunk_tag: &str) -> String {
    let html = format!(
        r#"<!doctype html><html><head>
        <script type="importmap">
        {{
          "imports": {{
            "react": "https://gh.test/assets/react-{react_tag}.js",
            "react/": "https://gh.test/assets/react-sub/"
          }}
        }}
        </script>
        <script type="module" src="/assets/entry.js"></script>
        </head><body></body></html>"#
    );

    let mut tab = BrowserTab::new(1024, 768);
    tab.load_page("https://gh.test/org/repo", &html, "", JsPolicy::default())
        .expect("load_page");

    tab.deliver_module_source(
        "https://gh.test/assets/entry.js",
        r#"
        import { rTag } from "react";
        import { jTag } from "react/jsx-runtime";
        import { cTag } from "../chunks/sub.js";
        window.__staticOut = rTag + "|" + jTag + "|" + cTag;
        import("https://gh.test/assets/code-view-1.js").catch(() => {});
        "#,
    );
    tab.deliver_module_source(
        &format!("https://gh.test/assets/react-{react_tag}.js"),
        &format!(r#"export const rTag = "R:{react_tag}";"#),
    );
    tab.deliver_module_source(
        "https://gh.test/assets/react-sub/jsx-runtime",
        &format!(r#"export const jTag = "J:{chunk_tag}";"#),
    );
    tab.deliver_module_source(
        "https://gh.test/chunks/sub.js",
        &format!(r#"export const cTag = "C:{chunk_tag}";"#),
    );

    // After static deps arrive, entry.js executes and requests dynamic code-view-1.js.
    assert!(
        tab.pending_module_urls()
            .iter()
            .any(|u| u == "https://gh.test/assets/code-view-1.js")
    );
    tab.deliver_module_source(
        "https://gh.test/assets/code-view-1.js",
        r#"import { rTag } from "react"; export const cvOut = "CV:" + rTag;"#,
    );
    let _ = tab.settle_universal_frame(8);

    tab.eval_zerojs(
        r#"
        import("https://gh.test/assets/code-view-1.js").then(m => {
            window.__dynCodeView = m.cvOut;
        });
        import("react").then(r => {
            window.__dynReact = r.rTag;
        });
        "#,
    )
    .expect("dynamic import calls");
    let _ = tab.settle_universal_frame(8);

    assert!(
        tab.load_page_faults().is_empty(),
        "unexpected faults: {:?}",
        tab.load_page_faults()
    );
    let s = tab.eval_zerojs("window.__staticOut").expect("staticOut");
    let d1 = tab.eval_zerojs("window.__dynCodeView").expect("dynCodeView");
    let d2 = tab.eval_zerojs("window.__dynReact").expect("dynReact");
    let (JsVal::Str(sv), JsVal::Str(dv1), JsVal::Str(dv2)) = (s, d1, d2) else {
        panic!("expected string outputs");
    };
    format!("{sv}::{dv1}::{dv2}")
}

#[test]
fn importmap_bare_specifier_static_dynamic_and_counterfactual() {
    let mut rng = 0x51a7_2026_0003_0003u64;
    let r1 = format!("{:08x}", splitmix64(&mut rng) & 0xffff_ffff);
    let c1 = format!("{:08x}", splitmix64(&mut rng) & 0xffff_ffff);
    let r2 = format!("{:08x}", splitmix64(&mut rng) & 0xffff_ffff);
    let c2 = format!("{:08x}", splitmix64(&mut rng) & 0xffff_ffff);

    let out1 = eval_importmap_variant(&r1, &c1);
    let out2 = eval_importmap_variant(&r2, &c2);
    assert_eq!(out1, format!("R:{r1}|J:{c1}|C:{c1}::CV:R:{r1}::R:{r1}"));
    assert_eq!(out2, format!("R:{r2}|J:{c2}|C:{c2}::CV:R:{r2}::R:{r2}"));
    assert_ne!(out1, out2, "counterfactual importmaps must yield distinct outputs");
}

#[test]
fn egress_canonicalizes_non_escaping_dotdot_and_blocks_smuggling_counterfactual() {
    let mut net = NetCapability::default();
    net.allowed_hosts.push("crates.io".to_string());
    let mut rng = 0x51a7_2026_0004_0004u64;
    for _ in 0..64 {
        let t1 = splitmix64(&mut rng) & 0xffff_ffff;
        let t2 = t1 ^ 0x1234_5678;
        let u1 = format!("https://crates.io/_app/immutable/nodes/../chunks/{t1:08x}.js");
        let u2 = format!("https://crates.io/_app/immutable/nodes/../chunks/{t2:08x}.js");
        assert!(!url_has_path_smuggling(&u1));
        assert!(!url_has_path_smuggling(&u2));
        let c1 = check_egress_url(&u1, &net).expect("u1 allowed");
        let c2 = check_egress_url(&u2, &net).expect("u2 allowed");
        assert_eq!(c1, format!("https://crates.io/_app/immutable/chunks/{t1:08x}.js"));
        assert_eq!(c2, format!("https://crates.io/_app/immutable/chunks/{t2:08x}.js"));
        assert_ne!(c1, c2);
    }
    for bad in [
        "https://crates.io/../../etc/passwd",
        "https://crates.io/../escape.js",
        "https://crates.io/_app/%2e%2e/chunks/a.js",
        "https://crates.io/_app/nodes%2f../chunks/a.js",
        "https://crates.io/_app/nodes%5c../chunks/a.js",
        "https://crates.io/_app/nodes\\../chunks/a.js",
        "https://crates.io/_app/a%00b.js",
        "https://crates.io/_app/\x07bad.js",
    ] {
        assert!(url_has_path_smuggling(bad), "must flag smuggling: {bad}");
        assert!(
            matches!(check_egress_url(bad, &net), Err(JsTrap::EgressBlocked(_))),
            "must block egress: {bad}"
        );
    }
}

#[test]
fn window_location_host_and_port_counterfactual() {
    let mut vm = RegVm::new(JsPolicy::default());
    vm.install_web_apis();
    vm.set_page_url("https://archive.org/details/ia");
    let arch = vm
        .eval_ts("[window.location.host, window.location.hostname, window.location.port].join('|')")
        .expect("archive.org location");
    assert_eq!(vm.format_word(arch), "archive.org|archive.org|");

    let mut rng = 0x51a7_2026_0005_0005u64;
    for _ in 0..32 {
        let h1 = format!("h{:x}.example.test", splitmix64(&mut rng) & 0xffff_ffff);
        let h2 = format!("h{:x}.example.test", splitmix64(&mut rng) & 0xffff_ffff);
        let p1 = 1000 + (splitmix64(&mut rng) % 8000);
        let p2 = 1000 + (splitmix64(&mut rng) % 8000);
        vm.set_page_url(&format!("https://{h1}:{p1}/path?x=1#y"));
        let w1 = vm
            .eval_ts("[location.host, location.hostname, location.port].join('|')")
            .expect("loc1");
        let r1 = vm.format_word(w1);
        vm.set_page_url(&format!("https://{h2}:{p2}/path?x=1#y"));
        let w2 = vm
            .eval_ts("[location.host, location.hostname, location.port].join('|')")
            .expect("loc2");
        let r2 = vm.format_word(w2);
        assert_eq!(r1, format!("{h1}:{p1}|{h1}|{p1}"));
        assert_eq!(r2, format!("{h2}:{p2}|{h2}|{p2}"));
        if (&h1, p1) != (&h2, p2) {
            assert_ne!(r1, r2);
        }
        vm.set_page_url(&format!("https://{h1}:443/default"));
        let w_def = vm
            .eval_ts("[location.host, location.port].join('|')")
            .expect("loc default port");
        let r_def = vm.format_word(w_def);
        assert_eq!(r_def, format!("{h1}|"));
    }
}

fn sha256_hex(data: &[u8]) -> String {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4,
        0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe,
        0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f,
        0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7,
        0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc,
        0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b,
        0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116,
        0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7,
        0xc67178f2,
    ];
    let mut h: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
        0x5be0cd19,
    ];
    let bit_len = (data.len() as u64).wrapping_mul(8);
    let mut buf = data.to_vec();
    buf.push(0x80);
    while (buf.len() % 64) != 56 {
        buf.push(0);
    }
    buf.extend_from_slice(&bit_len.to_be_bytes());
    for chunk in buf.chunks_exact(64) {
        let mut w = [0u32; 64];
        for i in 0..16 {
            let b = i * 4;
            w[i] = u32::from_be_bytes([chunk[b], chunk[b + 1], chunk[b + 2], chunk[b + 3]]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16].wrapping_add(s0).wrapping_add(w[i - 7]).wrapping_add(s1);
        }
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh] = h;
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let t1 = hh.wrapping_add(s1).wrapping_add(ch).wrapping_add(K[i]).wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let t2 = s0.wrapping_add(maj);
            hh = g;
            g = f;
            f = e;
            e = d.wrapping_add(t1);
            d = c;
            c = b;
            b = a;
            a = t1.wrapping_add(t2);
        }
        for (slot, delta) in h.iter_mut().zip([a, b, c, d, e, f, g, hh]) {
            *slot = slot.wrapping_add(delta);
        }
    }
    let mut out = String::with_capacity(64);
    for word in h {
        use std::fmt::Write;
        let _ = write!(&mut out, "{word:08x}");
    }
    out
}

fn strip_lean_comments(src: &str) -> String {
    let bytes = src.as_bytes();
    let mut out = String::with_capacity(src.len());
    let mut i = 0usize;
    let mut block_depth = 0usize;
    while i < bytes.len() {
        if i + 1 < bytes.len() && bytes[i] == b'/' && bytes[i + 1] == b'-' {
            block_depth += 1;
            i += 2;
            continue;
        }
        if block_depth > 0 {
            if i + 1 < bytes.len() && bytes[i] == b'-' && bytes[i + 1] == b'/' {
                block_depth -= 1;
                i += 2;
            } else {
                if bytes[i] == b'\n' {
                    out.push('\n');
                }
                i += 1;
            }
            continue;
        }
        if i + 1 < bytes.len() && bytes[i] == b'-' && bytes[i + 1] == b'-' {
            while i < bytes.len() && bytes[i] != b'\n' {
                i += 1;
            }
            continue;
        }
        out.push(bytes[i] as char);
        i += 1;
    }
    out
}

#[test]
fn blindbrowser_kernel_laws_lean_sha256_and_zero_tcb_audit() {
    let manifest_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let lean_path = manifest_dir.join("proofs/BlindBrowserKernelLaws.lean");
    let raw = std::fs::read(&lean_path).expect("read proofs/BlindBrowserKernelLaws.lean");
    let text = std::str::from_utf8(&raw).expect("Lean proof file must be valid UTF-8");
    assert!(text.is_ascii(), "Lean proof file must be pure 7-bit ASCII");
    assert_eq!(
        sha256_hex(&raw),
        BLINDBROWSER_KERNEL_LAWS_SHA256,
        "BlindBrowserKernelLaws.lean SHA-256 lock mismatch"
    );
    let code_only = strip_lean_comments(text);
    for tok in code_only.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_')) {
        assert!(
            !matches!(tok, "sorry" | "axiom" | "native_decide" | "admit"),
            "forbidden ZeroTcbSpec token '{tok}' in BlindBrowserKernelLaws.lean"
        );
    }
    for theorem in [
        "remove_dot_segments_no_parent_step",
        "dotdot_knockout_escapes_root",
        "gc_backoff_sublinear_sweeps",
        "zero_backoff_knockout_violates_sublinear",
        "composed_tree_finite_termination",
        "composed_tree_knockout_exceeds_budget",
        "intrinsic_only_proto_guard_sound",
        "knockout_proto_guard_allows_intrinsic_mutation",
        "module_lifecycle_irreflexive",
        "module_dag_diamond_accepted",
        "cyclic_module_graph_rejected_witness",
    ] {
        assert!(code_only.contains(theorem), "missing theorem {theorem}");
    }
}

#[test]
fn lean_differential_conformance_all_five_kernel_laws() {
    // 1. RFC 3986 stack dot-segment normalizer + root-escape negative knockout
    assert_eq!(rfc3986_remove_dot_segments("/a/../../etc"), "/etc");
    assert_eq!(
        rfc3986_remove_dot_segments(&rfc3986_remove_dot_segments("/a/b/./../c")),
        "/a/c"
    );
    let mut net = NetCapability::default();
    net.allowed_hosts.push("crates.io".to_string());
    assert_eq!(
        check_egress_url("https://crates.io/_app/immutable/a/../b.js", &net).expect("safe"),
        "https://crates.io/_app/immutable/b.js"
    );
    assert!(check_egress_url("https://crates.io/a/../../etc", &net).is_err());

    // 2. GC exponential cooldown doubling + tight-heap survival
    let mut rng = 0x51a7_2026_0006_0006u64;
    let keep = 700 + (splitmix64(&mut rng) % 40);
    let mut tight = JsPolicy {
        max_heap_objects: 1024,
        max_fuel: 2_000_000,
        ..JsPolicy::default()
    };
    tight.net.allowed_hosts.push("crates.io".to_string());
    let mut gc_vm = RegVm::new(tight);
    let surviving = gc_vm
        .eval_ts(&format!(
            "const a = []; for (let i = 0; i < {keep}; i++) a.push({{ k: i }}); \
             let s = 0; for (let j = 0; j < 8000; j++) {{ const t = {{ x: j }}; s += t.x; }} \
             a.length + ':' + s"
        ))
        .expect("exponential cooldown GC must survive churn");
    assert_eq!(gc_vm.format_word(surviving), format!("{keep}:{}", 8000 * 7999 / 2));
    assert!(gc_vm.heap_len() < 1024);

    // 3. ComposedTree finite termination over ShadowRoot + <slot> + display:contents
    let html = r#"<!doctype html><html><body>
        <div id="host"><span id="light">hi</span></div>
        <div id="wrap" style="display:contents"><p id="inner">ok</p></div>
        </body></html>"#;
    let mut doc = parse_html5(html);
    let host_id = doc
        .nodes
        .iter()
        .find(|n| matches!(&n.kind, NodeKind::Element(e) if e.id == "host"))
        .expect("host")
        .id;
    let sr = doc.attach_shadow(host_id, ShadowMode::Open).expect("shadow");
    let slot = doc.create_element("slot");
    let fb = doc.create_element("em");
    let _ = doc.append_child(slot, fb);
    let _ = doc.append_child(sr, slot);
    let composed: Vec<usize> = doc.composed_tree(0).take(1024).collect();
    assert!(!composed.is_empty() && composed.len() < 1024);
    assert!(composed.contains(&host_id));

    // 4. Intrinsic-only prototype W^X guard + mutation negative knockout
    let mut proto_vm = RegVm::new(JsPolicy::default());
    let user_res = proto_vm
        .eval_ts("function U() {} U.prototype.tag = 'user_ok'; (new U()).tag")
        .expect("userObject prototype write allowed");
    assert_eq!(proto_vm.format_word(user_res), "user_ok");
    let intr_res = proto_vm.eval_ts("Object.prototype.polluted = 1;");
    assert!(
        matches!(intr_res, Err(JsTrap::PrototypePollutionBlocked))
            || proto_vm.eval_ts("({}).polluted").expect("read") == JsWord::UNDEFINED,
        "intrinsicProto mutation must be rejected"
    );

    // 5. ModuleRecord lifecycle, diamond DAG acceptance, and cycle/failed knockout
    let mut tab = BrowserTab::new(800, 600);
    tab.set_async_fetch_enabled(true);
    tab.set_script_loader(FetchHook(Arc::new(|u: &str| match u {
        "https://mod.test/a.js" => {
            Ok("import { b } from './b.js'; import { c } from './c.js'; \
                window.__dag = b + ':' + c;"
                .to_string())
        }
        "https://mod.test/b.js" => {
            Ok("import { d } from './d.js'; export const b = 'B' + d;".into())
        }
        "https://mod.test/c.js" => {
            Ok("import { d } from './d.js'; export const c = 'C' + d;".into())
        }
        "https://mod.test/d.js" => {
            Ok("window.__dCount = (window.__dCount || 0) + 1; export const d = 'D';".into())
        }
        "https://mod.test/cyc1.js" => {
            Ok("import { y } from './cyc2.js'; export const x = 'X' + (y || '');".into())
        }
        "https://mod.test/cyc2.js" => {
            Ok("import { x } from './cyc1.js'; export const y = 'Y';".into())
        }
        _ => Err(format!("404:{u}")),
    })));
    tab.load_page(
        "https://mod.test/",
        r#"<!doctype html><html><head>
            <script type="module" src="/a.js"></script>
            <script type="module" src="/cyc1.js"></script>
        </head><body></body></html>"#,
        "",
        JsPolicy::default(),
    )
    .expect("load_page");
    let _ = tab.settle_universal_frame(8);
    assert_eq!(tab.settle_universal_frame(8), 0);
    assert_eq!(tab.module_record_state("https://mod.test/a.js"), Some("evaluated"));
    assert_eq!(tab.module_record_state("https://mod.test/d.js"), Some("evaluated"));
    assert_eq!(tab.eval_zerojs("window.__dag").expect("dag"), JsVal::Str("BD:CD".into()));
    assert_eq!(tab.eval_zerojs("window.__dCount").expect("dCount"), JsVal::Num(1.0));
    assert_eq!(tab.module_record_state("https://mod.test/cyc1.js"), Some("evaluated"));

    tab.eval_zerojs(
        "window.__failRej = ''; \
         import('https://mod.test/missing.js').catch(e => { window.__failRej = String(e); });",
    )
    .expect("failed dyn import");
    let _ = tab.settle_universal_frame(8);
    assert_eq!(tab.module_record_state("https://mod.test/missing.js"), Some("failed"));
    let fail_str = tab.eval_zerojs("window.__failRej").expect("failRej");
    assert!(matches!(fail_str, JsVal::Str(ref s) if !s.is_empty()));
}

fn run_promise_all_import_mount(tag_a: u64, tag_b: u64) -> String {
    let mut tab = BrowserTab::new(1024, 768);
    tab.set_async_fetch_enabled(true);
    tab.set_script_loader(FetchHook(Arc::new(move |u: &str| match u {
        "https://app.test/m/a.js" => Ok(format!("export const va = 'A:{tag_a:08x}';")),
        "https://app.test/m/b.js" => Ok(format!("export const vb = 'B:{tag_b:08x}';")),
        _ => Err(format!("missing:{u}")),
    })));
    tab.load_page(
        "https://app.test/",
        r#"<!doctype html><html><body>
        <div id="mount">loading</div>
        <script>
        Promise.all([import('/m/a.js'), import('/m/b.js')]).then(([ma, mb]) => {
            document.getElementById('mount').textContent = ma.va + '|' + mb.vb;
        });
        </script>
        </body></html>"#,
        "",
        JsPolicy::default(),
    )
    .expect("load_page");
    let cyc = tab.settle_universal_frame(8);
    assert!(cyc >= 1);
    assert_eq!(tab.settle_universal_frame(8), 0);
    assert_eq!(tab.module_record_state("https://app.test/m/a.js"), Some("evaluated"));
    assert_eq!(tab.module_record_state("https://app.test/m/b.js"), Some("evaluated"));
    let JsVal::Str(txt) = tab
        .eval_zerojs("document.getElementById('mount').textContent")
        .expect("mount text")
    else {
        panic!("expected string");
    };
    txt
}

#[test]
fn dynamic_import_promise_all_dom_mount_counterfactual() {
    let mut rng = 0x51a7_2026_0007_0007u64;
    let a1 = splitmix64(&mut rng) & 0xffff_ffff;
    let b1 = splitmix64(&mut rng) & 0xffff_ffff;
    let a2 = a1 ^ 0x0102_0304;
    let b2 = b1 ^ 0x0506_0708;
    let out1 = run_promise_all_import_mount(a1, b1);
    let out2 = run_promise_all_import_mount(a2, b2);
    assert_eq!(out1, format!("A:{a1:08x}|B:{b1:08x}"));
    assert_eq!(out2, format!("A:{a2:08x}|B:{b2:08x}"));
    assert_ne!(out1, out2);
}

#[test]
fn dynamic_stylesheet_link_load_and_error_events_counterfactual() {
    let mut rng = 0x51a7_2026_0008_0008u64;
    let t1 = splitmix64(&mut rng) & 0xffff_ffff;
    let t2 = t1 ^ 0x0f0e_0d0c;

    let run_css = |tag: u64, use_tick: bool| -> String {
        let mut policy = JsPolicy::default();
        policy.net.allowed_hosts.push("cdn.test".to_string());
        let mut tab = BrowserTab::new(1024, 768);
        tab.load_page(
            "https://cdn.test/",
            r#"<!doctype html><html><head>
            <link id="init_css" rel="stylesheet" href="/static.css"
                onload="window.__initFired = (window.__initFired || 0) + 1;">
            </head><body><div id="css_out">pending</div></body></html>"#,
            "",
            policy,
        )
        .expect("load_page");
        tab.eval_zerojs(&format!(
            "window.__initFired = 0; \
             new Promise((resolve) => {{ \
                 const l = document.createElement('link'); \
                 l.rel = 'stylesheet'; \
                 l.href = '/chunk-{tag:08x}.css'; \
                 l.addEventListener('load', () => resolve('loaded:{tag:08x}')); \
                 document.head.appendChild(l); \
             }}).then(v => {{ document.getElementById('css_out').textContent = v; }}); \
             const bad = document.createElement('link'); \
             bad.rel = 'stylesheet'; \
             bad.href = 'https://evil.invalid/blocked.css'; \
             bad.onerror = () => {{ window.__cssErr = 'err'; }}; \
             document.head.appendChild(bad);"
        ))
        .expect("append link");
        if use_tick {
            let _ = tab.tick_event_loop(16, 1024.0, 768.0, 50_000);
        } else {
            let _ = tab.settle_universal_frame(8);
        }
        assert_eq!(tab.eval_zerojs("window.__initFired").expect("initFired"), JsVal::Num(0.0));
        assert_eq!(tab.eval_zerojs("window.__cssErr").expect("cssErr"), JsVal::Str("err".into()));
        assert!(!tab.blocked_traps().is_empty());
        let JsVal::Str(out) = tab
            .eval_zerojs("document.getElementById('css_out').textContent")
            .expect("css_out")
        else {
            panic!("expected string");
        };
        out
    };

    let o1 = run_css(t1, false);
    let o2 = run_css(t2, true);
    assert_eq!(o1, format!("loaded:{t1:08x}"));
    assert_eq!(o2, format!("loaded:{t2:08x}"));
    assert_ne!(o1, o2);
}

#[test]
fn esm_parent_dot_segments_and_drain_settle_counterfactual() {
    let mut rng = 0x51a7_2026_0009_0009u64;
    let run_variant = |tag: u64| -> String {
        let mut policy = JsPolicy::default();
        policy.net.allowed_hosts.push("esm.test".to_string());
        let mut tab = BrowserTab::new(1024, 768);
        let entry_url = "https://esm.test/_app/immutable/nodes/2.js";
        let chunk_url = format!("https://esm.test/_app/immutable/chunks/c-{tag:08x}.js");
        let entry_src = format!(
            "import {{ val }} from '../chunks/c-{tag:08x}.js'; \
             document.getElementById('out').textContent = 'esm:' + val;"
        );
        let chunk_src = format!("export const val = 'k-{tag:08x}';");
        let cu = Arc::new((chunk_url.clone(), chunk_src));
        let eu = Arc::new((entry_url.to_string(), entry_src));
        let cu2 = Arc::clone(&cu);
        let eu2 = Arc::clone(&eu);
        tab.set_script_loader(FetchHook(Arc::new(move |u| {
            if u == eu2.0 {
                Ok(eu2.1.clone())
            } else if u == cu2.0 {
                Ok(cu2.1.clone())
            } else {
                Err(format!("miss:{u}"))
            }
        })));
        let html = concat!(
            "<!doctype html><html><body><div id='out'>init</div>",
            "<script type='module' src='https://esm.test/_app/immutable/nodes/2.js'></script>",
            "</body></html>",
        );
        tab.load_page("https://esm.test/", html, "", policy).expect("load esm");
        let _ = tab.settle_universal_frame(8);
        assert_eq!(tab.module_record_state(&chunk_url), Some("evaluated"));
        tab.eval_zerojs("document.getElementById('out').textContent")
            .map(|v| match v {
                JsVal::Str(s) => s,
                other => format!("{other:?}"),
            })
            .expect("out")
    };
    let a = splitmix64(&mut rng) & 0xffff_ffff;
    let b = a ^ 0x1357_2468;
    let r1 = run_variant(a);
    let r2 = run_variant(b);
    assert_eq!(r1, format!("esm:k-{a:08x}"));
    assert_eq!(r2, format!("esm:k-{b:08x}"));
    assert_ne!(r1, r2);
}

#[test]
fn request_headers_spread_dom_parser_and_intl_date_counterfactual() {
    let mut rng = 0x51a7_2026_000A_000Au64;
    let mut vm = RegVm::new(JsPolicy::default());
    vm.install_web_apis();

    for _ in 0..8 {
        let k1 = format!("x-tok-{}", splitmix64(&mut rng) & 0xffff);
        let v1 = format!("val-{:08x}", splitmix64(&mut rng) & 0xffff_ffff);
        let v2 = format!("val-{:08x}", (splitmix64(&mut rng) ^ 0x9999) & 0xffff_ffff);
        let day = (splitmix64(&mut rng) % 28) + 1;
        let eval_one = |vm: &mut RegVm, val: &str, d: u64| -> String {
            let src = format!(
                r#"
                const hdr = new Headers();
                hdr.set("{k1}", "{val}");
                const req = new Request("https://api.test/v1", {{ headers: hdr }});
                const spread = [...req.headers].map(p => p[0] + "=" + p[1]).join(",");
                const xml = '<feed><entry><title>{val}</title>'
                    + '<link rel="alternate" href="https://blog.test/{d}"/>'
                    + '<published>2026-09-{d:02}T00:00:00+00:00</published></entry></feed>';
                const doc = new DOMParser().parseFromString(xml, "application/xml");
                const entry = doc.querySelector(":root > entry");
                const title = entry.querySelector(":scope > title")?.textContent;
                const href = entry
                    .querySelector(':scope > link[rel="alternate"]')?.getAttribute("href");
                const dt = new Date(entry.querySelector(":scope > published")?.textContent);
                const fmt = new Intl.DateTimeFormat("en-US", {{
                    dateStyle: "medium",
                    timeZone: "UTC",
                }}).format(dt);
                spread + "|" + title + "|" + href + "|" + fmt
                "#
            );
            let w = vm.eval_ts(&src).expect("eval request/domparser/intl");
            vm.format_word(w)
        };
        let o1 = eval_one(&mut vm, &v1, day);
        let o2 = eval_one(&mut vm, &v2, (day % 28) + 1);
        assert!(o1.contains(&format!("{k1}={v1}")), "o1={o1}");
        assert!(o1.contains(&format!("Sep {day}, 2026")), "o1={o1}");
        assert_ne!(o1, o2);
    }
}

#[test]
fn webidl_dom_proto_accessors_and_template_whitespace_counterfactual() {
    let mut rng = 0x51a7_2026_000B_000Bu64;
    let mut vm = RegVm::new(JsPolicy::default());
    vm.install_web_apis();
    let mut doc = parse_html5(
        "<!doctype html><html><body><div id='host'></div></body></html>",
    );

    for _ in 0..8 {
        let tok1 = format!("btn_{:08x}", splitmix64(&mut rng) & 0xffff_ffff);
        let tok2 = format!("btn_{:08x}", (splitmix64(&mut rng) ^ 0x55aa) & 0xffff_ffff);
        let run_case = |vm: &mut RegVm, d: &mut blindbrowser::Document, tok: &str| -> String {
            let src = format!(
                r#"
                const fcDesc = Object.getOwnPropertyDescriptor(Node.prototype, "firstChild");
                const nsDesc = Object.getOwnPropertyDescriptor(Node.prototype, "nextSibling");
                const tpl1 = document.createElement("template");
                tpl1.innerHTML = "<!----> <!---->";
                const c0 = fcDesc.get.call(tpl1.content);
                const ws0 = nsDesc.get.call(c0);
                const c1 = nsDesc.get.call(ws0);
                const tpl2 = document.createElement("template");
                tpl2.innerHTML = '<form><input/> <input/> <button>{tok}</button></form>';
                const form = fcDesc.get.call(tpl2.content);
                const i0 = fcDesc.get.call(form);
                const sp0 = nsDesc.get.call(i0);
                const i1 = nsDesc.get.call(sp0);
                const sp1 = nsDesc.get.call(i1);
                const btn = nsDesc.get.call(sp1);
                [
                    typeof fcDesc.get,
                    typeof nsDesc.get,
                    tpl1.content.childNodes.length,
                    c0.nodeType,
                    ws0.nodeType,
                    c1.nodeType,
                    form.childNodes.length,
                    sp0.nodeType,
                    sp1.nodeType,
                    btn.tagName,
                    btn.textContent,
                ].join("|")
                "#
            );
            let w = vm.eval_ts_with_doc(&src, Some(d)).expect("eval dom proto + ws");
            vm.format_word(w)
        };
        let r1 = run_case(&mut vm, &mut doc, &tok1);
        let r2 = run_case(&mut vm, &mut doc, &tok2);
        assert_eq!(r1, format!("function|function|3|8|3|8|5|3|3|BUTTON|{tok1}"));
        assert_eq!(r2, format!("function|function|3|8|3|8|5|3|3|BUTTON|{tok2}"));
        assert_ne!(r1, r2);
    }
}
