//! Counterfactual laws for Wave H22 Lane 4 (Strimzi overview forensics):
//! - S1: CSS Media Queries 4 Sec 3 tokenization (`)and (`, `and(`, `or(`, `not(`)
//! - S2: CSS 2.2 Sec 9.4.1 & 9.5 non-BFC float propagation vs BFC isolation
//! - S3: CSS 2.2 Sec 10.3.9 shrink-to-fit `inline-block` wrapping `display: block`
//! - S4: CSS 2.2 Sec 10.1 & 10.2 `%` width inside non-replaced `display: inline`

#![forbid(unsafe_code)]

use blindbrowser::css_cascade::MediaEnv;
use blindbrowser::css_grid_table::layout_document_v2;
use blindbrowser::css_layout::PaintCmd;
use blindbrowser::html5_tree::parse_html5;

fn splitmix64(state: &mut u64) -> u64 {
    *state = state.wrapping_add(0x9e3779b97f4a7c15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d049bb133111eb);
    z ^ (z >> 31)
}

fn has_text(cmds: &[PaintCmd], needle: &str) -> bool {
    cmds.iter().any(|c| matches!(c, PaintCmd::TextRun { text, .. } if text.contains(needle)))
}

struct RectF {
    x: f32,
    y: f32,
    w: f32,
    h: f32,
}

fn bounds_of(
    scene: &blindbrowser::css_layout::LayoutScene,
    doc: &blindbrowser::html_dom::Document,
    id: &str,
) -> RectF {
    let (x, y, w, h) = scene.signed_bounds_of(doc.get_element_by_id(id).unwrap()).unwrap();
    RectF { x, y, w, h }
}

#[test]
fn law_s1_media_query_adjacent_parens_and_keywords() {
    let mut rng = 0x51a0_2026_0001_u64;
    for _ in 0..8 {
        let lo = 640 + (splitmix64(&mut rng) % 300) as u32;
        let span = 200 + (splitmix64(&mut rng) % 300) as u32;
        let hi = lo + span;
        let mid = lo + span / 2;
        let below = lo - 50;
        let above = hi + 50;

        let html = format!(
            r#"<!doctype html><html><head><style>
            @media only screen and (min-width: {lo}px)and (max-width: {hi}px){{.adj{{display:none}}}}
            @media (min-width: {lo}px)and(max-width: {hi}px){{.tight{{display:none}}}}
            @media (min-width: {hi}px)or(max-width: {lo}px){{.disj{{display:none}}}}
            @media screen and not(max-width: {lo}px){{.neg{{display:none}}}}
            @media ((min-width: {lo}px)and (max-width: {hi}px)){{.nested{{display:none}}}}
            @media brand{{.bad_brand{{display:none}}}}
            @media not-found{{.bad_not{{display:none}}}}
            @media order{{.bad_or{{display:none}}}}
            @media android{{.bad_and{{display:none}}}}
            </style></head><body>
            <div class="adj">ADJ</div>
            <div class="tight">TIGHT</div>
            <div class="disj">DISJ</div>
            <div class="neg">NEG</div>
            <div class="nested">NESTED</div>
            <div class="bad_brand">BRAND</div>
            <div class="bad_not">NOTFOUND</div>
            <div class="bad_or">ORDER</div>
            <div class="bad_and">ANDROID</div>
            <div>BODY</div></body></html>"#
        );
        let doc = parse_html5(&html);

        let s_mid = layout_document_v2(&doc, "", &MediaEnv::new(mid, 800));
        let s_below = layout_document_v2(&doc, "", &MediaEnv::new(below, 800));
        let s_above = layout_document_v2(&doc, "", &MediaEnv::new(above, 800));

        assert!(!has_text(&s_mid.paint_cmds, "ADJ"), "mid={mid} in [{lo},{hi}]");
        assert!(!has_text(&s_mid.paint_cmds, "TIGHT"), "tight and( in [{lo},{hi}]");
        assert!(!has_text(&s_mid.paint_cmds, "NESTED"), "nested paren in [{lo},{hi}]");
        assert!(has_text(&s_mid.paint_cmds, "DISJ"), "disj should stay visible at mid");
        assert!(!has_text(&s_mid.paint_cmds, "NEG"), "not(max-width:{lo}) matches at {mid}");

        assert!(has_text(&s_below.paint_cmds, "ADJ"), "below={below} outside [{lo},{hi}]");
        assert!(has_text(&s_below.paint_cmds, "TIGHT"));
        assert!(has_text(&s_below.paint_cmds, "NESTED"));
        assert!(!has_text(&s_below.paint_cmds, "DISJ"), "disj matches at below={below}");
        assert!(has_text(&s_below.paint_cmds, "NEG"), "not(max-width:{lo}) false at {below}");

        assert!(has_text(&s_above.paint_cmds, "ADJ"), "above={above} outside [{lo},{hi}]");
        assert!(!has_text(&s_above.paint_cmds, "DISJ"), "disj matches at above={above}");

        assert_ne!(
            has_text(&s_mid.paint_cmds, "ADJ"),
            has_text(&s_below.paint_cmds, "ADJ")
        );
        assert_ne!(
            has_text(&s_mid.paint_cmds, "DISJ"),
            has_text(&s_above.paint_cmds, "DISJ")
        );

        for bad in ["BRAND", "NOTFOUND", "ORDER", "ANDROID"] {
            assert!(has_text(&s_mid.paint_cmds, bad), "identifier {bad} must not match");
        }
    }
}

#[test]
fn law_s2_non_bfc_float_propagates_and_bfc_isolates() {
    let mut rng = 0x52a0_2026_0002_u64;
    let env = MediaEnv::new(1000, 800);

    for _ in 0..6 {
        let fh = 160.0 + (splitmix64(&mut rng) % 180) as f32;
        let pad_t = 12.0 + (splitmix64(&mut rng) % 36) as f32;

        // 1. Auto-height non-BFC wrapper propagates float to sibling clear:both footer.
        let html_unbounded = format!(
            r#"<!doctype html><html><body style="margin:0">
            <div id="wrap"><div id="flt" style="float:right;width:75%;height:{fh}px;background:#0f0">MAIN</div></div>
            <div id="foot" style="position:relative;clear:both;height:80px;background:#000;color:#fff">FOOT</div>
            </body></html>"#
        );
        let doc_u = parse_html5(&html_unbounded);
        let scene_u = layout_document_v2(&doc_u, "", &env);
        let wrap_u = bounds_of(&scene_u, &doc_u, "wrap");
        let foot_u = bounds_of(&scene_u, &doc_u, "foot");
        assert_eq!(wrap_u.h, 0.0, "non-BFC wrap must not expand to enclose float");
        assert!(foot_u.y >= fh, "foot.y={} must clear propagated float height {fh}", foot_u.y);
        assert_ne!(foot_u.y, 0.0);

        // 2. Negative BFC counterfactual: fixed-height wrap (50px < fh)
        //    overflow:visible leaks float (foot.y >= fh); overflow:hidden isolates (foot.y == 50).
        let mk_fixed = |ov: &str| {
            format!(
                r#"<!doctype html><html><body style="margin:0">
                <div id="wrap" style="overflow:{ov};height:50px">
                  <div id="flt" style="float:right;width:75%;height:{fh}px;background:#0f0">MAIN</div>
                </div>
                <div id="foot" style="clear:both;height:40px;background:#000">FOOT</div>
                </body></html>"#
            )
        };
        let d_vis = parse_html5(&mk_fixed("visible"));
        let d_hid = parse_html5(&mk_fixed("hidden"));
        let s_vis = layout_document_v2(&d_vis, "", &env);
        let s_hid = layout_document_v2(&d_hid, "", &env);
        let f_vis = bounds_of(&s_vis, &d_vis, "foot");
        let f_hid = bounds_of(&s_hid, &d_hid, "foot");
        assert!(f_vis.y >= fh, "overflow:visible must leak float: f_vis.y={} < {fh}", f_vis.y);
        assert_eq!(f_hid.y, 50.0, "overflow:hidden BFC must isolate float: f_hid.y={}", f_hid.y);
        assert_ne!(f_vis.y, f_hid.y);

        // 3. Auto-height BFC (overflow:hidden) encloses float itself.
        let html_bfc = format!(
            r#"<!doctype html><html><body style="margin:0">
            <div id="wrap" style="overflow:hidden">
              <div style="float:right;width:75%;height:{fh}px">MAIN</div>
            </div>
            <div id="after" style="height:20px">AFTER</div>
            </body></html>"#
        );
        let d_bfc = parse_html5(&html_bfc);
        let s_bfc = layout_document_v2(&d_bfc, "", &env);
        let w_bfc = bounds_of(&s_bfc, &d_bfc, "wrap");
        let a_bfc = bounds_of(&s_bfc, &d_bfc, "after");
        assert!(w_bfc.h >= fh, "BFC wrap must enclose float: h={} < {fh}", w_bfc.h);
        assert!(a_bfc.y >= fh, "after BFC wrap must start below {fh}: y={}", a_bfc.y);

        // 4. Nested pure-block wrapper + non-zero padding-top translates float bottom accurately.
        let html_nested = format!(
            r#"<!doctype html><html><body style="margin:0">
            <div id="outer">
              <div id="mid" style="padding-top:{pad_t}px">
                <div style="float:right;width:60%;height:{fh}px">MAIN</div>
              </div>
            </div>
            <div id="foot" style="clear:both;height:30px">FOOT</div>
            </body></html>"#
        );
        let d_nes = parse_html5(&html_nested);
        let s_nes = layout_document_v2(&d_nes, "", &env);
        let f_nes = bounds_of(&s_nes, &d_nes, "foot");
        assert!(
            f_nes.y >= pad_t + fh,
            "nested foot.y={} must clear pad_t+fh={}",
            f_nes.y,
            pad_t + fh
        );
    }
}

#[test]
fn law_s3_inline_block_shrink_wraps_block_children() {
    let mut rng = 0x53a0_2026_0003_u64;
    for _ in 0..4 {
        let vw = 900 + (splitmix64(&mut rng) % 400) as u32;
        let pad_x = 8 + (splitmix64(&mut rng) % 10) as u32;
        let env = MediaEnv::new(vw, 600);

        let mk_html = |span_disp: &str| {
            format!(
                r#"<!doctype html><html><head><style>
                body{{margin:0}}
                .menu{{float:right;text-align:center;background:#fee}}
                .menu span{{display:{span_disp}}}
                .menu a{{display:block;padding:12px {pad_x}px}}
                </style></head><body>
                <div class="menu">
                  <span id="s1"><a id="a1">One</a></span>
                  <span id="s2"><a id="a2">Two</a></span>
                  <span id="s3"><a id="a3">Three</a></span>
                </div></body></html>"#
            )
        };
        let d_ib = parse_html5(&mk_html("inline-block"));
        let d_bk = parse_html5(&mk_html("block"));
        let s_ib = layout_document_v2(&d_ib, "", &env);
        let s_bk = layout_document_v2(&d_bk, "", &env);

        let b1 = bounds_of(&s_ib, &d_ib, "s1");
        let b2 = bounds_of(&s_ib, &d_ib, "s2");
        let b3 = bounds_of(&s_ib, &d_ib, "s3");
        let a1 = bounds_of(&s_ib, &d_ib, "a1");

        assert_eq!(b1.y, b2.y, "inline-block items must sit on one row");
        assert_eq!(b2.y, b3.y, "inline-block items must sit on one row");
        assert!(
            b1.x < b2.x && b2.x < b3.x,
            "items must flow horizontally: {} {} {}",
            b1.x,
            b2.x,
            b3.x
        );
        assert!(b1.w < (vw / 3) as f32, "s1.w={} must shrink-wrap, not fill vw={vw}", b1.w);
        assert!(a1.w < (vw / 3) as f32, "a1.w={} must shrink-wrap, not fill vw={vw}", a1.w);

        let k1 = bounds_of(&s_bk, &d_bk, "s1");
        let k3 = bounds_of(&s_bk, &d_bk, "s3");
        assert!(k3.y > k1.y, "display:block counterfactual must stack vertically");
        assert_ne!(b3.y, k3.y);
    }

    // Multi-child inline-block: container shrinks to widest block child,
    // and shorter block sibling stretches to that resolved inner width.
    let env = MediaEnv::new(800, 400);
    let html = r#"<!doctype html><html><body style="margin:0">
      <div id="ib" style="display:inline-block">
        <div id="short" style="display:block">A</div>
        <div id="long" style="display:block">LongerMenuItem</div>
      </div>
    </body></html>"#;
    let doc = parse_html5(html);
    let scene = layout_document_v2(&doc, "", &env);
    let ib = bounds_of(&scene, &doc, "ib");
    let short_b = bounds_of(&scene, &doc, "short");
    let long_b = bounds_of(&scene, &doc, "long");
    assert!(ib.w < 300.0, "multi-child inline-block must shrink: {}", ib.w);
    assert_eq!(short_b.w, ib.w, "shorter block child must stretch to inline-block width");
    assert_eq!(long_b.w, ib.w, "widest block child matches inline-block width");
}

#[test]
fn law_s4_inline_preserves_containing_block_pct_width_for_replaced() {
    let mut rng = 0x54a0_2026_0004_u64;
    let env = MediaEnv::new(1280, 720);

    let w1 = 140.0 + (splitmix64(&mut rng) % 100) as f32;
    let w2 = 280.0 + (splitmix64(&mut rng) % 120) as f32;

    let mk_html = |lw_style: &str, inner: &str| {
        format!(
            r#"<!doctype html><html><head><style>
            body{{margin:0}}
            .lw{{{lw_style}}}
            .pl{{width:100%}}
            </style></head><body>
            <div class="lw">{inner}</div>
            </body></html>"#
        )
    };

    let d1 = parse_html5(&mk_html(
        &format!("display:inline-block;width:{w1}px;height:40px"),
        r#"<a href="/"><img id="im" class="pl" width="601" height="157" src="logo.png"></a>"#,
    ));
    let d2 = parse_html5(&mk_html(
        &format!("display:inline-block;width:{w2}px;height:40px"),
        r#"<a href="/"><img id="im" class="pl" width="601" height="157" src="logo.png"></a>"#,
    ));
    let d_nested = parse_html5(&mk_html(
        &format!("display:inline-block;width:{w1}px;height:40px"),
        r#"<a href="/" style="padding:0 12px"><span><img id="im" class="pl" width="601" height="157" src="logo.png"></span></a>"#,
    ));
    let d_auto = parse_html5(&mk_html(
        "display:inline-block",
        r#"<a href="/"><img id="im" class="pl" width="601" height="157" src="logo.png"></a>"#,
    ));

    let s1 = layout_document_v2(&d1, "", &env);
    let s2 = layout_document_v2(&d2, "", &env);
    let s_nested = layout_document_v2(&d_nested, "", &env);
    let s_auto = layout_document_v2(&d_auto, "", &env);

    let b1 = bounds_of(&s1, &d1, "im");
    let b2 = bounds_of(&s2, &d2, "im");
    let bn = bounds_of(&s_nested, &d_nested, "im");
    let ba = bounds_of(&s_auto, &d_auto, "im");

    assert!((b1.w - w1).abs() <= 1.0, "expected img.w~{w1}, got {}", b1.w);
    assert!((b2.w - w2).abs() <= 1.0, "expected img.w~{w2}, got {}", b2.w);
    assert!((bn.w - w1).abs() <= 1.0, "nested inline with padding expected img.w~{w1}, got {}", bn.w);
    assert_eq!(ba.w, 601.0, "auto-width inline-block keeps natural img width 601, got {}", ba.w);
    assert_ne!(b1.w, b2.w);
    assert_ne!(b1.w, ba.w);
}
