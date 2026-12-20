//! Counterfactual layout laws for CSS 2.2 Sec 10.6.4 OOF definite-height containment,
//! CSS Flexbox Sec 9.4 cross-axis stretch, and replaced SVG intrinsic ratio preservation.

#![forbid(unsafe_code)]

use blindbrowser::css_cascade::MediaEnv;
use blindbrowser::css_grid_table::layout_document_v2;
use blindbrowser::html5_tree::parse_html5;

fn splitmix_range_u32(state: &mut u64, lo: u32, hi: u32) -> u32 {
    *state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    lo + ((z ^ (z >> 31)) % u64::from(hi - lo + 1)) as u32
}

fn within_one_px(actual: u32, expected: u32) -> bool {
    actual.abs_diff(expected) <= 1
}

#[test]
fn law_h15_oof_fixed_flex_svg_stays_intrinsic_across_random_viewports() {
    let html = r#"<!doctype html><html><body style="margin:0;">
        <div id="bar" style="position:fixed;bottom:0;left:1rem;width:16rem;display:flex;align-items:stretch;">
            <svg id="icon" width="22" height="22" viewBox="0 0 22 22">
                <circle cx="11" cy="11" r="10"></circle>
            </svg>
        </div>
        <div id="blk_bar" style="position:fixed;bottom:0;left:20rem;width:16rem;">
            <div style="display:block;">
                <div id="nested_flex" style="display:flex;align-items:stretch;">
                    <svg id="nested_icon" width="22" height="22" viewBox="0 0 22 22">
                        <circle cx="11" cy="11" r="10"></circle>
                    </svg>
                </div>
            </div>
        </div>
    </body></html>"#;

    let doc = parse_html5(html);
    let icon_id = doc.get_element_by_id("icon").expect("icon");
    let bar_id = doc.get_element_by_id("bar").expect("bar");
    let nested_icon_id = doc.get_element_by_id("nested_icon").expect("nested_icon");
    let nested_flex_id = doc.get_element_by_id("nested_flex").expect("nested_flex");

    let mut seed = 0x15F1_A001u64;
    let mut prev_icon_wh = None;
    for iter in 0..24 {
        let vp_w = splitmix_range_u32(&mut seed, 200, 1600);
        let vp_h = splitmix_range_u32(&mut seed, 200, 1200);
        let env = MediaEnv::new(vp_w, vp_h);

        let scene_a = layout_document_v2(&doc, "", &env);
        let scene_b = layout_document_v2(&doc, "", &env);
        assert_eq!(scene_a.bounds_of(bar_id), scene_b.bounds_of(bar_id), "iter={iter} non-det bar");
        assert_eq!(scene_a.bounds_of(icon_id), scene_b.bounds_of(icon_id), "iter={iter} non-det icon");
        assert_eq!(
            scene_a.bounds_of(nested_icon_id),
            scene_b.bounds_of(nested_icon_id),
            "iter={iter} non-det nested_icon"
        );

        let (_, _, iw, ih) = scene_a.bounds_of(icon_id).expect("icon bounds");
        assert!(
            within_one_px(iw, 22) && within_one_px(ih, 22),
            "iter={iter} vp=({vp_w}x{vp_h}) direct icon blew up to {iw}x{ih}"
        );
        let (_, _, nw, nh) = scene_a.bounds_of(nested_icon_id).expect("nested icon bounds");
        assert!(
            within_one_px(nw, 22) && within_one_px(nh, 22),
            "iter={iter} vp=({vp_w}x{vp_h}) nested icon blew up to {nw}x{nh}"
        );
        let (_, _, _, bh) = scene_a.bounds_of(bar_id).expect("bar bounds");
        assert!(
            within_one_px(bh, 22),
            "iter={iter} vp=({vp_w}x{vp_h}) fixed auto bar blew up to h={bh}"
        );
        let (_, _, _, nfh) = scene_a.bounds_of(nested_flex_id).expect("nested flex bounds");
        assert!(
            within_one_px(nfh, 22),
            "iter={iter} vp=({vp_w}x{vp_h}) nested flex blew up to h={nfh}"
        );
        if let Some(prev) = prev_icon_wh {
            assert_eq!((iw, ih), prev, "icon size must be invariant to viewport cb_h={vp_h}");
        }
        prev_icon_wh = Some((iw, ih));
    }

    // Counterfactual: non-replaced auto-height flex item stays intrinsic in auto-height fixed
    // flex bar, while an explicit definite height on the flex bar MUST stretch it.
    let cf_html = r#"<!doctype html><html><body style="margin:0;">
        <div id="auto_bar" style="position:fixed;bottom:0;left:0;width:256px;display:flex;align-items:stretch;">
            <div id="auto_item" style="width:40px;"></div>
        </div>
        <div id="def_bar" style="position:fixed;bottom:0;left:300px;width:256px;height:140px;display:flex;align-items:stretch;">
            <div id="def_item" style="width:40px;"></div>
        </div>
    </body></html>"#;
    let cf_doc = parse_html5(cf_html);
    let env = MediaEnv::new(1024, 768);
    let cf_scene = layout_document_v2(&cf_doc, "", &env);
    let (_, _, _, auto_h) = cf_scene.bounds_of(cf_doc.get_element_by_id("auto_item").unwrap()).unwrap();
    let (_, _, _, def_h) = cf_scene.bounds_of(cf_doc.get_element_by_id("def_item").unwrap()).unwrap();
    assert_ne!(auto_h, def_h, "auto-height vs definite-height flex item must differ");
    assert_eq!(auto_h, 0, "empty auto-height item inside auto fixed flex must stay 0px");
    assert_eq!(def_h, 140, "empty auto-height item inside height:140px flex must stretch to 140px");
}

#[test]
fn law_h15_oof_both_vertical_insets_definite_vs_single_inset_indefinite() {
    let html = r#"<!doctype html><html><body style="margin:0;">
        <div id="both" style="position:absolute;left:0;width:120px;top:10px;bottom:20px;"></div>
        <div id="top_only" style="position:absolute;left:140px;width:120px;top:10px;display:flex;align-items:stretch;">
            <svg id="top_svg" width="22" height="22" viewBox="0 0 22 22"></svg>
        </div>
        <div id="bot_only" style="position:absolute;left:280px;width:120px;bottom:20px;display:flex;align-items:stretch;">
            <svg id="bot_svg" width="22" height="22" viewBox="0 0 22 22"></svg>
        </div>
    </body></html>"#;

    let doc = parse_html5(html);
    let both_id = doc.get_element_by_id("both").unwrap();
    let top_id = doc.get_element_by_id("top_only").unwrap();
    let bot_id = doc.get_element_by_id("bot_only").unwrap();
    let top_svg = doc.get_element_by_id("top_svg").unwrap();
    let bot_svg = doc.get_element_by_id("bot_svg").unwrap();

    let mut seed = 0x15F1_B002u64;
    for iter in 0..24 {
        let vp_w = splitmix_range_u32(&mut seed, 420, 1600);
        let vp_h = splitmix_range_u32(&mut seed, 200, 1200);
        let env = MediaEnv::new(vp_w, vp_h);
        let scene = layout_document_v2(&doc, "", &env);

        let (_, by, _, bh) = scene.bounds_of(both_id).unwrap();
        let expected_h = vp_h - 30;
        assert!(within_one_px(by, 10), "iter={iter} both.y={by}");
        assert!(
            within_one_px(bh, expected_h),
            "iter={iter} vp_h={vp_h} both.h={bh} expected={expected_h}"
        );

        let (_, _, _, th) = scene.bounds_of(top_id).unwrap();
        let (_, _, tsw, tsh) = scene.bounds_of(top_svg).unwrap();
        assert!(within_one_px(th, 22), "iter={iter} top_only.h={th} vp_h={vp_h}");
        assert!(within_one_px(tsw, 22) && within_one_px(tsh, 22), "iter={iter} top_svg={tsw}x{tsh}");
        assert_ne!(bh, th, "iter={iter} definite both-insets must differ from auto single-inset");

        let (_, _, _, bth) = scene.bounds_of(bot_id).unwrap();
        let (_, _, bsw, bsh) = scene.bounds_of(bot_svg).unwrap();
        assert!(within_one_px(bth, 22), "iter={iter} bot_only.h={bth} vp_h={vp_h}");
        assert!(within_one_px(bsw, 22) && within_one_px(bsh, 22), "iter={iter} bot_svg={bsw}x{bsh}");
    }
}

#[test]
fn law_h15_flex_line_stretch_and_definite_cross_preserved() {
    let mut seed = 0x15F1_C003u64;
    for iter in 0..16 {
        let sib_h = splitmix_range_u32(&mut seed, 40, 140);
        let def_h = splitmix_range_u32(&mut seed, 60, 200);
        let col_w = splitmix_range_u32(&mut seed, 120, 360);
        let vp_h = splitmix_range_u32(&mut seed, 400, 1000);

        let html = format!(
            r#"<!doctype html><html><body style="margin:0;">
                <div id="multi" style="display:flex;align-items:stretch;width:300px;">
                    <div id="tall" style="width:60px;height:{sib_h}px;"></div>
                    <div id="auto_sib" style="width:60px;"></div>
                </div>
                <div id="definite_row" style="display:flex;align-items:stretch;width:300px;height:{def_h}px;">
                    <div id="def_child" style="width:60px;"></div>
                </div>
                <div id="col_flex" style="display:flex;flex-direction:column;align-items:stretch;width:{col_w}px;">
                    <div id="col_child" style="height:24px;"></div>
                </div>
                <div style="display:block;height:500px;width:300px;">
                    <div id="inflow_auto_flex" style="display:flex;align-items:stretch;">
                        <svg id="inflow_svg" width="22" height="22" viewBox="0 0 22 22"></svg>
                    </div>
                </div>
            </body></html>"#
        );
        let doc = parse_html5(&html);
        let env = MediaEnv::new(900, vp_h);
        let scene = layout_document_v2(&doc, "", &env);

        let (_, _, _, auto_sib_h) = scene.bounds_of(doc.get_element_by_id("auto_sib").unwrap()).unwrap();
        assert!(
            within_one_px(auto_sib_h, sib_h),
            "iter={iter} auto_sib.h={auto_sib_h} must stretch to sibling height {sib_h}"
        );

        let (_, _, _, def_child_h) = scene.bounds_of(doc.get_element_by_id("def_child").unwrap()).unwrap();
        assert!(
            within_one_px(def_child_h, def_h),
            "iter={iter} def_child.h={def_child_h} must stretch to container height {def_h}"
        );

        let (_, _, col_child_w, _) = scene.bounds_of(doc.get_element_by_id("col_child").unwrap()).unwrap();
        assert!(
            within_one_px(col_child_w, col_w),
            "iter={iter} col_child.w={col_child_w} must stretch to column width {col_w}"
        );

        let (_, _, iw, ih) = scene.bounds_of(doc.get_element_by_id("inflow_svg").unwrap()).unwrap();
        assert!(
            within_one_px(iw, 22) && within_one_px(ih, 22),
            "iter={iter} inflow_svg blew up inside height:500px block to {iw}x{ih}"
        );
    }

    // Exact nominal witnesses cited in contract: 80px sibling stretch and 120px definite container.
    let nominal = r#"<!doctype html><html><body style="margin:0;">
        <div style="display:flex;align-items:stretch;width:200px;">
            <div style="width:50px;height:80px;"></div>
            <div id="sib80" style="width:50px;"></div>
        </div>
        <div style="display:flex;align-items:stretch;width:200px;height:120px;">
            <div id="def120" style="width:50px;"></div>
        </div>
    </body></html>"#;
    let doc = parse_html5(nominal);
    let scene = layout_document_v2(&doc, "", &MediaEnv::new(800, 600));
    let (_, _, _, sib80_h) = scene.bounds_of(doc.get_element_by_id("sib80").unwrap()).unwrap();
    let (_, _, _, def120_h) = scene.bounds_of(doc.get_element_by_id("def120").unwrap()).unwrap();
    assert_eq!(sib80_h, 80, "multi-sibling line stretch must hit 80px");
    assert_eq!(def120_h, 120, "definite-height flex container must stretch item to 120px");
}
