//! Counterfactual layout laws for CSS Sizing 3 replaced `<img>` natural dimensions.

#![forbid(unsafe_code)]

use blindbrowser::css_cascade::MediaEnv;
use blindbrowser::css_grid_table::layout_document_v2;
use blindbrowser::html5_tree::parse_html5;
use blindbrowser::{BrowserTab, JsPolicy};

fn splitmix_range_u32(state: &mut u64, lo: u32, hi: u32) -> u32 {
    *state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    lo + ((z ^ (z >> 31)) % u64::from(hi - lo + 1)) as u32
}

#[test]
fn law_h17_quarkus_banner_and_max_height_and_dlang_ratios() {
    let html = concat!(
        "<!doctype html><html><body style=\"margin:0;\">",
        "<div style=\"width:208px;height:40px;\">",
        "<img id=\"qlogo\" src=\"logo.webp\" style=\"width:100%;max-width:100%;\">",
        "</div>",
        "<img id=\"sq\" src=\"sq.png\" style=\"max-height:30px;\">",
        "<img id=\"dman\" src=\"dman.png\">",
        "<img id=\"dman_w\" src=\"dman.png\" style=\"width:80px;\">",
        "<img id=\"attrs\" src=\"a.png\" width=\"120\" height=\"60\">",
        "<img id=\"wonly\" src=\"w.png\" width=\"400\">",
        "</body></html>",
    );
    let env = MediaEnv::new(1024, 768);
    let doc_undecoded = parse_html5(html);
    let qlogo_u = doc_undecoded.get_element_by_id("qlogo").expect("qlogo");
    let scene_u = layout_document_v2(&doc_undecoded, "", &env);
    let (_, _, uw, uh) = scene_u.bounds_of(qlogo_u).expect("undecoded qlogo");
    assert_eq!(uw, 208);

    let mut doc = doc_undecoded.clone();
    let qlogo = doc.get_element_by_id("qlogo").expect("qlogo");
    let sq = doc.get_element_by_id("sq").expect("sq");
    let dman = doc.get_element_by_id("dman").expect("dman");
    let dman_w = doc.get_element_by_id("dman_w").expect("dman_w");
    let attrs = doc.get_element_by_id("attrs").expect("attrs");
    let wonly = doc.get_element_by_id("wonly").expect("wonly");

    assert!(doc.set_img_natural_size(qlogo, 601, 93));
    assert!(doc.set_img_natural_size(sq, 121, 121));
    assert!(doc.set_img_natural_size(dman, 160, 301));
    assert!(doc.set_img_natural_size(dman_w, 160, 301));
    assert!(doc.set_img_natural_size(attrs, 601, 93));
    assert!(doc.set_img_natural_size(wonly, 601, 93));

    let scene = layout_document_v2(&doc, "", &env);
    let (_, _, qw, qh) = scene.bounds_of(qlogo).expect("decoded qlogo");
    assert!(qw.abs_diff(208) <= 1, "expected qlogo w~208, got {qw}");
    assert!(qh.abs_diff(32) <= 1, "expected qlogo h~32, got {qh}");
    assert_ne!(qh, uh, "decoded qlogo must differ from undecoded fallback h={uh}");

    let (_, _, sw, sh) = scene.bounds_of(sq).expect("sq");
    assert!(sw.abs_diff(30) <= 1 && sh.abs_diff(30) <= 1, "expected sq ~30x30, got {sw}x{sh}");

    let (_, _, dw, dh) = scene.bounds_of(dman).expect("dman");
    assert_eq!((dw, dh), (160, 301), "unconstrained dman must keep 160x301");
    let (_, _, dw2, dh2) = scene.bounds_of(dman_w).expect("dman_w");
    assert!(dw2.abs_diff(80) <= 1 && dh2.abs_diff(151) <= 1, "expected dman_w ~80x151, got {dw2}x{dh2}");

    let (_, _, aw, ah) = scene.bounds_of(attrs).expect("attrs");
    assert_eq!((aw, ah), (120, 60), "explicit HTML width/height attrs must win over natural size");

    let (_, _, ow, oh) = scene.bounds_of(wonly).expect("wonly");
    assert_eq!(ow, 400);
    assert!(oh.abs_diff(62) <= 1, "single HTML width attr should use natural ratio, got h={oh}");
    assert_ne!(oh, 225, "single HTML width attr must not fall back to 16:9 when decoded");
}

#[test]
fn law_h17_splitmix64_aspect_ratio_tracking_and_css_override() {
    let html = concat!(
        "<!doctype html><html><body style=\"margin:0;\">",
        "<img id=\"auto_w\" src=\"a.png\" style=\"width:200px;\">",
        "<img id=\"fixed_css\" src=\"b.png\" style=\"width:80px;height:50px;\">",
        "</body></html>",
    );
    let env = MediaEnv::new(1024, 768);
    let base_doc = parse_html5(html);
    let auto_id = base_doc.get_element_by_id("auto_w").expect("auto_w");
    let fixed_id = base_doc.get_element_by_id("fixed_css").expect("fixed_css");

    let mut seed = 0x17A1_5EEDu64;
    for iter in 0..16 {
        let nat_w = splitmix_range_u32(&mut seed, 60, 800);
        let nat_h = splitmix_range_u32(&mut seed, 40, 600);
        let mut doc = base_doc.clone();
        assert!(doc.set_img_natural_size(auto_id, nat_w, nat_h));
        assert!(doc.set_img_natural_size(fixed_id, nat_w, nat_h));

        let scene = layout_document_v2(&doc, "", &env);
        let (_, _, aw, ah) = scene.bounds_of(auto_id).expect("auto bounds");
        let exp_h = (200.0_f64 * f64::from(nat_h) / f64::from(nat_w)).round() as u32;
        assert_eq!(aw, 200, "iter={iter}");
        assert!(
            ah.abs_diff(exp_h) <= 2,
            "iter={iter} nat={nat_w}x{nat_h} expected h~{exp_h}, got {ah}"
        );

        let (_, _, fw, fh) = scene.bounds_of(fixed_id).expect("fixed bounds");
        assert_eq!((fw, fh), (80, 50), "iter={iter} explicit CSS width/height must override natural");
        let nat_h_at_80 = (80.0_f64 * f64::from(nat_h) / f64::from(nat_w)).round() as u32;
        if nat_h_at_80.abs_diff(50) > 2 {
            assert_ne!(fh, nat_h_at_80, "iter={iter} explicit CSS height must not track natural");
        }
    }
}

#[test]
fn law_h17_set_img_load_state_persists_and_relayouts() {
    let html = concat!(
        "<!doctype html><html><body style=\"margin:0;\">",
        "<div style=\"width:208px;height:40px;\">",
        "<img id=\"logo\" src=\"logo.webp\" style=\"width:100%;max-width:100%;\">",
        "</div>",
        "</body></html>",
    );
    let mut tab = BrowserTab::new(1024, 768);
    tab.load_page("https://example.test/", html, "", JsPolicy::default())
        .expect("load_page");
    let logo_id = tab.document().get_element_by_id("logo").expect("logo");
    assert_eq!(tab.document().img_natural_size(logo_id), None);
    let (_, _, _, h_before) = tab.layout().bounds_of(logo_id).expect("initial bounds");
    assert_ne!(h_before, 32);

    let gen0 = tab.document().layout_dirty_gen;
    tab.set_img_load_state(logo_id, 601, 93, false);
    assert_eq!(tab.document().img_natural_size(logo_id), None);
    assert_eq!(tab.document().layout_dirty_gen, gen0);

    tab.set_img_load_state(logo_id, 0, 93, true);
    assert_eq!(tab.document().img_natural_size(logo_id), None);
    assert_eq!(tab.document().layout_dirty_gen, gen0);

    tab.set_img_load_state(logo_id, 601, 93, true);
    assert_eq!(tab.document().img_natural_size(logo_id), Some((601, 93)));
    let gen1 = tab.document().layout_dirty_gen;
    assert!(gen1 > gen0, "layout_dirty_gen must advance when natural size arrives");
    let (_, _, w1, h1) = tab.layout().bounds_of(logo_id).expect("decoded bounds");
    assert!(w1.abs_diff(208) <= 1 && h1.abs_diff(32) <= 1, "expected ~208x32, got {w1}x{h1}");

    // Idempotent duplicate update must not bump layout_dirty_gen.
    tab.set_img_load_state(logo_id, 601, 93, true);
    assert_eq!(tab.document().layout_dirty_gen, gen1);

    // Updating to a different natural size bumps layout_dirty_gen and updates layout.
    tab.set_img_load_state(logo_id, 160, 301, true);
    assert_eq!(tab.document().img_natural_size(logo_id), Some((160, 301)));
    assert!(tab.document().layout_dirty_gen > gen1);
    let (_, _, w2, h2) = tab.layout().bounds_of(logo_id).expect("tall bounds");
    assert!(w2.abs_diff(208) <= 1 && h2.abs_diff(391) <= 2, "expected ~208x391, got {w2}x{h2}");
}

#[test]
fn law_h17_nested_flex_quarkus_logo_shrink_and_ratio() {
    let html = concat!(
        "<!doctype html><html><body style=\"margin:0;\">",
        "<div id=\"wrap\" style=\"display:flex;align-items:center;width:208px;height:40px;\">",
        "<a id=\"lnk\" href=\"/\" style=\"display:flex;align-items:center;\">",
        "<img id=\"logo\" src=\"logo.webp\" style=\"width:100%;max-width:100%;\">",
        "</a></div>",
        "</body></html>",
    );
    let env = MediaEnv::new(1280, 720);
    let base_doc = parse_html5(html);
    let logo_id = base_doc.get_element_by_id("logo").expect("logo");
    let lnk_id = base_doc.get_element_by_id("lnk").expect("lnk");
    let wrap_id = base_doc.get_element_by_id("wrap").expect("wrap");

    let u_scene = layout_document_v2(&base_doc, "", &env);
    let (ux, uy, uw, uh) = u_scene.bounds_of(logo_id).expect("undecoded logo");
    eprintln!("UNDECODED logo=({ux},{uy},{uw},{uh}) lnk={:?} wrap={:?}", u_scene.bounds_of(lnk_id), u_scene.bounds_of(wrap_id));

    let mut doc = base_doc.clone();
    assert!(doc.set_img_natural_size(logo_id, 601, 93));
    let scene = layout_document_v2(&doc, "", &env);
    let (qx, qy, qw, qh) = scene.bounds_of(logo_id).expect("decoded logo");
    eprintln!("DECODED   logo=({qx},{qy},{qw},{qh}) lnk={:?} wrap={:?}", scene.bounds_of(lnk_id), scene.bounds_of(wrap_id));

    assert!(qw <= 208, "expected nested-flex logo w <= 208, got {qw}");
    assert!(qh <= 34, "expected nested-flex logo h <= 34, got {qh}");
    assert_ne!((qw, qh), (300, 150), "decoded nested-flex logo must not stay 300x150");
    assert_ne!(qh, uh, "decoded nested-flex logo height must differ from undecoded h={uh}");

    let mut seed = 0x17F1_EB5E_ED00_0001u64;
    for iter in 0..12 {
        let box_w = splitmix_range_u32(&mut seed, 120, 320);
        let nat_w = splitmix_range_u32(&mut seed, 400, 900);
        let nat_h = splitmix_range_u32(&mut seed, 60, 240);
        let h_dyn = format!(
            concat!(
                "<!doctype html><html><body style=\"margin:0;\">",
                "<div style=\"display:flex;align-items:center;width:{bw}px;height:200px;\">",
                "<a href=\"/\" style=\"display:flex;align-items:center;\">",
                "<img id=\"lg\" src=\"x.webp\" style=\"width:100%;max-width:100%;\">",
                "</a></div></body></html>"
            ),
            bw = box_w
        );
        let mut d = parse_html5(&h_dyn);
        let lid = d.get_element_by_id("lg").expect("lg");
        assert!(d.set_img_natural_size(lid, nat_w, nat_h));
        let sc = layout_document_v2(&d, "", &env);
        let (_, _, lw, lh) = sc.bounds_of(lid).expect("lg bounds");
        let exp_h = (f64::from(box_w) * f64::from(nat_h) / f64::from(nat_w)).round() as u32;
        assert!(
            lw.abs_diff(box_w) <= 1,
            "iter={iter} bw={box_w} nat={nat_w}x{nat_h} got w={lw}"
        );
        assert!(
            lh.abs_diff(exp_h) <= 2,
            "iter={iter} bw={box_w} nat={nat_w}x{nat_h} exp_h={exp_h} got h={lh}"
        );
    }
}
