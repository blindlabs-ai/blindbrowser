//! SplitMix64 counterfactual laws for CSS Cascade Level 4 `@import` expansion
//! (`css_import.rs` production module) and `stylesheet.rs` top-level `;` skipping.

#[path = "../../../firmware/blindos/cosmic_bridge/src/bin/css_import.rs"]
mod css_import;

use std::collections::HashMap;

use blindbrowser::css_cascade::parse_stylesheet_v2;
use blindbrowser::css_selectors::MediaEnv;
use blindbrowser::{BrowserTab, JsPolicy};

use css_import::{
    expand_css_imports_with, parse_import_spec, resolve_import_url, ImportBudget,
    MAX_CSS_IMPORTS, MAX_CSS_IMPORT_DEPTH,
};

fn splitmix64(state: &mut u64) -> u64 {
    *state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

fn env_for(w: u32, h: u32) -> MediaEnv {
    MediaEnv {
        viewport_w: w,
        viewport_h: h,
        dark_mode: false,
        root_font_px: 16,
        hovered: None,
        focused: None,
        scroll_y: 0,
    }
}

fn run_expand(
    root_url: &str,
    root_css: &str,
    max_bytes: usize,
    map: &HashMap<String, String>,
) -> (String, Vec<String>) {
    let mut calls = Vec::new();
    let mut budget = ImportBudget::new(MAX_CSS_IMPORTS, max_bytes);
    let out = expand_css_imports_with(root_url, root_css, &mut budget, &mut |u| {
        calls.push(u.to_owned());
        map.get(u).map(|b| (u.to_owned(), b.clone()))
    });
    (out.into_owned(), calls)
}

#[test]
fn law1_relative_resolution_uses_importing_stylesheet_base_not_page_root() {
    let mut rng = 0x4C6F_676F_3034_BEEFu64;
    for _ in 0..16 {
        let dir_id = (splitmix64(&mut rng) % 900) + 100;
        let sub_id = (splitmix64(&mut rng) % 900) + 100;
        let ver = splitmix64(&mut rng) % 9999;
        let px = 24 + (splitmix64(&mut rng) % 64) as u32;
        let base_sheet = format!("https://keras.io/d{dir_id}/docs.css?v={ver}");
        let mut map = HashMap::new();
        let nav_url = format!("https://keras.io/d{dir_id}/nav.css");
        let sub_url = format!("https://keras.io/d{dir_id}/s{sub_id}/logo.css");
        let shared_url = "https://keras.io/shared/base.css".to_string();
        map.insert(
            nav_url.clone(),
            format!("@import url('s{sub_id}/logo.css');\n.nav{{height:{px}px;}}"),
        );
        map.insert(
            sub_url.clone(),
            format!("@import \"../../shared/base.css\";\n.brand-logo{{width:{px}px;}}"),
        );
        map.insert(shared_url.clone(), "body{margin:0;}".to_string());

        let root_css = format!(
            "@charset \"UTF-8\";\n/* @import \"commented.css\"; */\n@import \"nav.css\";\n.tail{{padding:{px}px;}}"
        );
        let (expanded, calls) = run_expand(&base_sheet, &root_css, 1024 * 1024, &map);
        assert_eq!(calls, vec![nav_url, sub_url, shared_url]);
        let rules = parse_stylesheet_v2(&expanded, &env_for(1280, 720));
        assert!(rules.iter().any(|r| r.selector == ".brand-logo" && r.decls.iter().any(|d| d.prop == "width" && d.val == format!("{px}px"))));
        assert!(rules.iter().any(|r| r.selector == ".nav"));
        assert!(rules.iter().any(|r| r.selector == "body"));
        assert!(rules.iter().any(|r| r.selector == ".tail"));
        assert_eq!(
            resolve_import_url(&base_sheet, "nav.css").as_deref(),
            Some(format!("https://keras.io/d{dir_id}/nav.css").as_str())
        );
        assert_eq!(
            resolve_import_url(&base_sheet, "/root.css").as_deref(),
            Some("https://keras.io/root.css")
        );
        assert_eq!(
            resolve_import_url(&base_sheet, "//cdn.example.org/a.css").as_deref(),
            Some("https://cdn.example.org/a.css")
        );
    }
}

#[test]
fn law2_syntax_forms_and_media_layer_supports_counterfactual() {
    let mut rng = 0x1A2B_3C4D_5E6F_7788u64;
    let mut prev_narrow: Option<bool> = None;
    let mut prev_wide: Option<bool> = None;

    for i in 0..8usize {
        let bp = 900 + ((splitmix64(&mut rng) % 400) as u32);
        let w_px = 20 + ((splitmix64(&mut rng) % 40) as u32);
        let mut map = HashMap::new();
        map.insert(
            "https://site.test/assets/a.css".to_string(),
            format!(".logo{{width:{w_px}px;}}"),
        );
        let import_line = match i % 5 {
            0 => format!("@import url(\"a.css\") screen and (min-width: {bp}px);"),
            1 => format!("@import url('a.css') screen and (min-width: {bp}px);"),
            2 => format!("@import url(a.css) screen and (min-width: {bp}px);"),
            3 => format!("@import \"a.css\" layer(brand) supports(display: flex) screen and (min-width: {bp}px);"),
            _ => format!("@IMPORT 'a.css' /* mq */ screen and (min-width: {bp}px);"),
        };
        let root_css = format!("@layer brand;\n{import_line}\n.keep{{display:block;}}");
        let (expanded, calls) = run_expand("https://site.test/assets/main.css", &root_css, 1024 * 1024, &map);
        assert_eq!(calls, vec!["https://site.test/assets/a.css"]);

        let narrow_rules = parse_stylesheet_v2(&expanded, &env_for(bp - 10, 720));
        let wide_rules = parse_stylesheet_v2(&expanded, &env_for(bp + 10, 720));
        let has_narrow = narrow_rules.iter().any(|r| r.selector == ".logo");
        let has_wide = wide_rules.iter().any(|r| r.selector == ".logo");
        assert!(!has_narrow, "bp={bp} narrow viewport must NOT match {expanded}");
        assert!(has_wide, "bp={bp} wide viewport MUST match {expanded}");
        prev_narrow = Some(has_narrow);
        prev_wide = Some(has_wide);
    }
    assert_eq!(prev_narrow, Some(false));
    assert_eq!(prev_wide, Some(true));

    // Counterfactual: same HTML with vs without @import changes rendered logo box width.
    let mut tab_no = BrowserTab::new(1280, 720);
    let mut tab_yes = BrowserTab::new(1280, 720);
    let html = "<!doctype html><html><body><div id='logo' class='logo'>K</div></body></html>";
    let mut map = HashMap::new();
    map.insert("https://keras.test/css/logo.css".to_string(), ".logo{display:block;width:36px;height:36px;}".to_string());
    let raw_css = "@import url(\"logo.css\");\nbody{margin:0;}";
    let (expanded_css, _) = run_expand("https://keras.test/css/main.css", raw_css, 1024 * 1024, &map);
    tab_no.load_page("https://keras.test/", html, raw_css, JsPolicy::default()).expect("load no-import");
    tab_yes.load_page("https://keras.test/", html, &expanded_css, JsPolicy::default()).expect("load with-import");
    let w_no = tab_no.eval_zerojs("document.getElementById('logo').getBoundingClientRect().width").ok();
    let w_yes = tab_yes.eval_zerojs("document.getElementById('logo').getBoundingClientRect().width").ok();
    assert_ne!(w_no, w_yes, "counterfactual width must differ with vs without @import");
    assert_eq!(w_yes, Some(blindbrowser::js_policy::JsVal::Num(36.0)));
}

#[test]
fn law3_cycle_depth_count_byte_and_ssrf_bounds_fail_closed() {
    let mut rng = 0xDEAD_BEEF_CAFE_0001u64;
    let tok = splitmix64(&mut rng) % 10_000;
    let mut map = HashMap::new();
    let a = format!("https://sec.test/a{tok}.css");
    let b = format!("https://sec.test/b{tok}.css");
    map.insert(b.clone(), format!("@import \"a{tok}.css\";\n@import \"a{tok}.css#x\";\n.b{{order:2;}}"));
    let (out, calls) = run_expand(
        &a,
        &format!(
            "@import \"a{tok}.css\";\n@import \"b{tok}.css\";\n\
             @import \"http://127.0.0.1/ssrf.css\";\n\
             @import \"http://169.254.169.254/latest/meta-data/\";\n\
             @import \"file:///etc/passwd\";\n\
             @import \"javascript:alert(1)\";\n\
             @import \"../%2e%2e/escape.css\";\n\
             @import \"missing.css\";\n\
             .a{{order:1;}}"
        ),
        1024 * 1024,
        &map,
    );
    assert_eq!(calls, vec![b, format!("https://sec.test/missing.css")]);
    assert!(out.contains(".b{order:2;}") && out.contains(".a{order:1;}"));

    // Depth cap <= 8
    let mut chain = HashMap::new();
    for d in 1..=14usize {
        chain.insert(
            format!("https://sec.test/c{d}.css"),
            format!("@import \"c{}.css\";\n.c{d}{{z-index:{d};}}", d + 1),
        );
    }
    let (d_out, d_calls) = run_expand("https://sec.test/c0.css", "@import \"c1.css\";", 1024 * 1024, &chain);
    assert_eq!(d_calls.len(), MAX_CSS_IMPORT_DEPTH);
    assert!(d_out.contains(".c8{z-index:8;}"));
    assert!(!d_out.contains(".c9{z-index:9;}"));

    // Import count cap <= 32
    let mut many_map = HashMap::new();
    let mut many_root = String::new();
    for k in 0..45usize {
        many_root.push_str(&format!("@import \"s{k}.css\";\n"));
        many_map.insert(format!("https://sec.test/s{k}.css"), format!(".s{k}{{gap:1px;}}"));
    }
    let (_, m_calls) = run_expand("https://sec.test/many.css", &many_root, 1024 * 1024, &many_map);
    assert_eq!(m_calls.len(), MAX_CSS_IMPORTS);

    // Shared byte cap stops accepting imports beyond max_bytes
    let mut big_map = HashMap::new();
    big_map.insert("https://sec.test/big.css".to_string(), ".x{color:red;}".repeat(40));
    let (b_out, _) = run_expand("https://sec.test/small.css", "@import \"big.css\";\n.tail{color:blue;}", 64, &big_map);
    assert!(!b_out.contains(".x{color:red;}"));
    assert!(b_out.contains(".tail{color:blue;}"));
}

#[test]
fn law4_post_rule_import_ignored_and_stylesheet_skips_unexpanded_cleanly() {
    let mut map = HashMap::new();
    map.insert("https://order.test/late.css".to_string(), ".late{color:red;}".to_string());

    for prelude in [
        "body{margin:0;}\n@import \"late.css\";\n.after{color:green;}",
        "@media screen{body{margin:0;}}\n@import \"late.css\";\n.after{color:green;}",
        "@layer base{body{margin:0;}}\n@import \"late.css\";\n.after{color:green;}",
        "@font-face{font-family:x;}\n@import \"late.css\";\n.after{color:green;}",
    ] {
        let (out, calls) = run_expand("https://order.test/main.css", prelude, 1024 * 1024, &map);
        assert!(calls.is_empty(), "post-rule @import MUST NOT fetch for: {prelude}");
        let rules = parse_stylesheet_v2(&out, &env_for(1280, 720));
        assert!(!rules.iter().any(|r| r.selector == ".late"));
        assert!(rules.iter().any(|r| r.selector == ".after"), "rule after unexpanded @import swallowed: {rules:?}");
    }

    // Direct stylesheet parser must skip unexpanded @import with ';' inside quotes
    // and preserve a following selector that itself contains ';' inside attribute quotes.
    let raw = "@import url(\"data:text/css;charset=utf-8,body{color:red}\");\n[data-k=\"a;b\"]{color:blue;}\n@import \"eof.css\";";
    let rules = parse_stylesheet_v2(raw, &env_for(1280, 720));
    assert_eq!(rules.len(), 1, "expected 1 rule after unexpanded @import, got: {rules:?}");
    assert_eq!(rules[0].selector, "[data-k=\"a;b\"]");

    // Unit check parse_import_spec with comments and empty layer() rejection.
    let spec = parse_import_spec("url(\"a;b.css\") /* c */ layer(ui) supports(display: grid) screen and (min-width: 600px)").unwrap();
    assert_eq!(spec.target, "a;b.css");
    assert_eq!(spec.layer.as_deref(), Some("ui"));
    assert_eq!(spec.supports.as_deref(), Some("display: grid"));
    assert_eq!(spec.media.as_deref(), Some("screen and (min-width: 600px)"));
    assert!(parse_import_spec("\"a.css\" layer()").is_none());
    assert!(parse_import_spec("\"a.css\" supports()").is_none());
}
