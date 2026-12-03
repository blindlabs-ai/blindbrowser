#![forbid(unsafe_code)]

use blindbrowser::css_cascade::{
    parse_stylesheet_v2, DisplayV2, MediaEnv, RuleIndex, StyleV2,
};
use blindbrowser::css_grid_table::layout_document_v2_with_rules;
use blindbrowser::css_layout::{ColorRgba, LayoutScene, PaintCmd};
use blindbrowser::html5_tree::parse_html5;

fn splitmix64(state: &mut u64) -> u64 {
    *state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

fn layout_html_css(html: &str, css: &str, env: &MediaEnv) -> (Vec<StyleV2>, LayoutScene) {
    let doc = parse_html5(html);
    let rules = parse_stylesheet_v2(css, env);
    let index = RuleIndex::build(&rules);
    let (scene, styles, _) = layout_document_v2_with_rules(&doc, &rules, Some(&index), env);
    (styles, scene)
}

fn find_text_x(scene: &LayoutScene, needle: &str) -> Option<u32> {
    scene.paint_cmds.iter().find_map(|c| match c {
        PaintCmd::TextRun { x, text, .. } if text.contains(needle) => Some(*x),
        _ => None,
    })
}

#[test]
fn law_1_mq4_range_syntax_counterfactual() {
    let mut rng = 0x51A7_C0DE_0001_u64;
    let css = "@media (width < 40rem) { .box { color: rgb(200, 10, 10); display: block; } }\n\
               @media (40rem <= width < 80rem) {\n\
                 .box { color: rgb(10, 180, 20); display: flex; }\n\
               }\n\
               @media (width >= 80rem) { .box { color: rgb(15, 25, 210); display: grid; } }\n\
               @media not(width < 48rem) { .wide { width: 480px; } }\n\
               @media (width < 48rem) { .wide { width: 120px; } }";
    let html = "<div class=\"box\">probe</div><div class=\"wide\">wide</div>";

    for _ in 0..8 {
        let w_sm = 320 + (splitmix64(&mut rng) % 300) as u32;
        let w_md = 640 + (splitmix64(&mut rng) % 600) as u32;
        let w_lg = 1280 + (splitmix64(&mut rng) % 400) as u32;
        let (st_sm, _) = layout_html_css(html, css, &MediaEnv::new(w_sm, 720));
        let (st_md, _) = layout_html_css(html, css, &MediaEnv::new(w_md, 720));
        let (st_lg, _) = layout_html_css(html, css, &MediaEnv::new(w_lg, 720));

        fn box_style(sts: &[StyleV2]) -> &StyleV2 {
            sts.iter()
                .find(|s| s.color.a == 255 && s.color != ColorRgba::BLACK)
                .unwrap()
        }
        let box_disp = |sts: &[StyleV2]| box_style(sts).display;
        let box_col = |sts: &[StyleV2]| box_style(sts).color;

        assert_eq!(box_disp(&st_sm), DisplayV2::Block);
        assert_eq!(box_disp(&st_md), DisplayV2::Flex);
        assert_eq!(box_disp(&st_lg), DisplayV2::Grid);
        assert_ne!(box_col(&st_sm), box_col(&st_md));
        assert_ne!(box_col(&st_md), box_col(&st_lg));

        let wide_w = |sts: &[StyleV2]| sts.iter().filter_map(|s| s.width).next().unwrap();
        assert_eq!(wide_w(&st_sm), 120);
        assert_eq!(wide_w(&st_lg), 480);
        assert_ne!(wide_w(&st_sm), wide_w(&st_lg));
    }
}

#[test]
fn law_2_cascade_layer_precedence_and_important_counterfactual() {
    let mut rng = 0x51A7_C0DE_0002_u64;
    let html = "<div id=\"target\" class=\"u\"><p id=\"imp\" class=\"iu\">x</p></div>\
                <span class=\"unlay\">y</span>";
    let env = MediaEnv::new(1280, 720);

    for _ in 0..8 {
        let r_base = 10 + (splitmix64(&mut rng) % 60) as u8;
        let g_util = 80 + (splitmix64(&mut rng) % 60) as u8;
        let b_unlay = 150 + (splitmix64(&mut rng) % 80) as u8;
        let css = format!(
            "@layer theme, base, components, utilities;\n\
             @layer utilities {{ .u {{ color: rgb(1, {g_util}, 2); }} \
               .iu {{ color: rgb(20, 20, 20) !important; }} }}\n\
             @layer base {{ div#target.u {{ color: rgb({r_base}, 1, 2); }} \
               p#imp.iu {{ color: rgb(9, {g_util}, 9) !important; }} }}\n\
             @layer theme {{ #target {{ color: rgb(250, 250, 250); }} }}\n\
             @layer utilities {{ .unlay {{ color: rgb(5, 5, 5); }} }}\n\
             .unlay {{ color: rgb(3, 4, {b_unlay}); }}\n\
             @layer base {{ .unlay {{ color: rgb(99, 99, 99); }} }}"
        );
        let (styles, _) = layout_html_css(html, &css, &env);
        let c_u = styles.iter().find(|s| s.color.g == g_util && s.color.r == 1).map(|s| s.color);
        let c_imp = styles.iter().find(|s| s.color.r == 9 && s.color.g == g_util).map(|s| s.color);
        let c_unlay = styles
            .iter()
            .find(|s| s.color.b == b_unlay && s.color.r == 3)
            .map(|s| s.color);

        assert!(c_u.is_some());
        assert!(c_imp.is_some());
        assert!(c_unlay.is_some());
        assert_ne!(c_u.unwrap(), ColorRgba { r: r_base, g: 1, b: 2, a: 255 });
        assert_ne!(c_imp.unwrap(), ColorRgba { r: 20, g: 20, b: 20, a: 255 });
    }
}

#[test]
fn law_3_tailwind_and_nextjs_multicolumn_grid_escaped_selectors() {
    let mut rng = 0x51A7_C0DE_0003_u64;
    let css = "@layer theme { :root { --container-2xs: 18rem; --fd-sidebar-width: 0px; } }\n\
               @layer utilities {\n\
                 .grid { display: grid; }\n\
                 .contents { display: contents; }\n\
                 .relative { position: relative; }\n\
                 .absolute { position: absolute; }\n\
                 .inset-0 { inset: 0px; }\n\
                 .hidden { display: none; }\n\
                 .grid-cols-1 { grid-template-columns: repeat(1, minmax(0, 1fr)); }\n\
                 .col-start-1 { grid-column-start: 1; }\n\
                 .row-start-1 { grid-row-start: 1; }\n\
                 .row-span-full { grid-row: 1 / -1; }\n\
                 .\\[grid-area\\:sidebar\\] { grid-area: sidebar; }\n\
                 .\\[grid-area\\:main\\] { grid-area: main; }\n\
                 @media (width >= 64rem) {\n\
                   .lg\\:grid-cols-\\[var\\(--container-2xs\\)_2\\.5rem_minmax\\(0\\,1fr\\)\\] {\n\
                     grid-template-columns: var(--container-2xs) 2.5rem minmax(0, 1fr);\n\
                   }\n\
                   .lg\\:col-start-3 { grid-column-start: 3; }\n\
                 }\n\
                 @media not all and (min-width: 64rem) {\n\
                   .max-lg\\:hidden { display: none; }\n\
                 }\n\
                 @container (width >= 961px) {\n\
                   .\\@min-\\[961px\\]\\:block { display: block; }\n\
                   :is(#nd-docs-layout:has(\
                     .\\@min-\\[961px\\]\\:layout\\:\\[--fd-sidebar-width\\:300px\\])) {\n\
                     --fd-sidebar-width: 300px;\n\
                   }\n\
                 }\n\
               }";

    let tw_html = concat!(
        "<div class=\"grid grid-cols-1 ",
        "lg:grid-cols-[var(--container-2xs)_2.5rem_minmax(0,1fr)]\">",
        "<div class=\"relative col-start-1 row-span-full row-start-1 max-lg:hidden\">",
        "<div class=\"absolute inset-0\">SIDEBAR_NAV</div>",
        "</div>",
        "<div class=\"row-start-1 lg:col-start-3\">MAIN_ARTICLE</div>",
        "</div>",
    );

    let nx_html = concat!(
        "<div id=\"nd-docs-layout\" class=\"grid\" ",
        "style=\"grid-template:'sidebar main' 1fr / ",
        "minmax(var(--fd-sidebar-width), 1fr) ",
        "minmax(0, calc(100% - var(--fd-sidebar-width)))\">",
        "<div class=\"hidden @min-[961px]:block ",
        "@min-[961px]:layout:[--fd-sidebar-width:300px] ",
        "[grid-area:sidebar]\">NX_SIDEBAR</div>",
        "<main class=\"contents\">",
        "<article class=\"[grid-area:main]\">NX_MAIN</article>",
        "</main>",
        "</div>",
    );

    for _ in 0..4 {
        let desk_w = 1280 + (splitmix64(&mut rng) % 200) as u32;
        let mob_w = 375 + (splitmix64(&mut rng) % 100) as u32;

        let (_, tw_desk) = layout_html_css(tw_html, css, &MediaEnv::new(desk_w, 720));
        let (_, tw_mob) = layout_html_css(tw_html, css, &MediaEnv::new(mob_w, 720));
        let sb_x = find_text_x(&tw_desk, "SIDEBAR_NAV").unwrap();
        let main_x = find_text_x(&tw_desk, "MAIN_ARTICLE").unwrap();
        let mob_main_x = find_text_x(&tw_mob, "MAIN_ARTICLE").unwrap();
        assert!(main_x > sb_x, "desktop main_x={main_x} must be > sidebar_x={sb_x}");
        assert!(find_text_x(&tw_mob, "SIDEBAR_NAV").is_none());
        assert_ne!(main_x, mob_main_x);

        let (_, nx_desk) = layout_html_css(nx_html, css, &MediaEnv::new(desk_w, 720));
        let nx_sb_x = find_text_x(&nx_desk, "NX_SIDEBAR").unwrap();
        let nx_main_x = find_text_x(&nx_desk, "NX_MAIN").unwrap();
        assert!(nx_main_x >= 300 && nx_main_x > nx_sb_x);
    }
}

#[test]
fn law_4_escaped_quote_in_layer_block_counterfactual() {
    let mut rng = 0x51A7_C0DE_0004_u64;
    for _ in 0..8 {
        let w = 200 + (splitmix64(&mut rng) % 300) as u32;
        let css = format!(
            "@layer utilities {{\n\
               .\\[content\\:\\'x\\'\\] {{ color: rgb(1, 2, 3); }}\n\
               .bg-\\[url\\(\\\"data\\:image\\/svg\\+xml\\;utf8\\,x\\\"\\)\\] {{ margin: 0; }}\n\
               .target-box {{ display: block; width: {w}px; }}\n\
             }}"
        );
        let html = "<div class=\"target-box\">probe</div>";
        let (styles, _) = layout_html_css(html, &css, &MediaEnv::new(1280, 720));
        let got_w = styles.iter().filter_map(|s| s.width).next();
        assert_eq!(got_w, Some(w));
    }
}
