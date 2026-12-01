//! Counterfactual K3 CSS3 cascade, Shadow <style>, var(--*), sticky/fixed, z-index & clip tests.

use crate::css_cascade::MediaEnv;
use crate::css_grid_table::layout_document_v2;
use crate::css_layout::{ColorRgba, LayoutScene, PaintCmd, RectU32};
use crate::css_measure::compute_box_styles;
use crate::css_text::text_width_px;
use crate::html5_tree::parse_html5;
use crate::html_dom::{parse_html_sanitized, NodeId, ShadowMode};

fn fill_rects_with_color(scene: &LayoutScene, color: ColorRgba) -> Vec<(usize, RectU32)> {
    let mut out = Vec::new();
    for (idx, cmd) in scene.paint_cmds.iter().enumerate() {
        if let PaintCmd::FillRect { rect, color: c, .. } = cmd {
            if *c == color {
                out.push((idx, *rect));
            }
        }
    }
    out
}

fn find_id(doc: &crate::html_dom::Document, want: &str) -> NodeId {
    doc.nodes
        .iter()
        .find(|n| doc.element(n.id).is_some_and(|e| e.id == want))
        .map(|n| n.id)
        .unwrap_or(0)
}

#[test]
fn k3_var_youtube_fallback_meta_case_and_self_ref() {
    let html = r#"
    <html>
      <head>
        <style>
          @charset "utf-8";
          @layer tokens, ui;
          @layer tokens {
            :root {
              --yt-spec-bg: #0f0f0f;
              --fds-BG: #18191a;
              --derived-bg: var(--yt-spec-bg);
            }
          }
          @layer ui {
            #yt { width: 200px; height: 40px; background: var(--derived-bg, #ffffff); }
            #meta { width: 200px; height: 40px; background: var(--fds-BG, #ffffff); }
            #fb { width: 200px; height: 40px; background: var(--does-not-exist, #223344); }
            #selfref {
              --yt-spec-bg: var(--yt-spec-bg, #999999);
              width: 200px;
              height: 40px;
              background: var(--yt-spec-bg);
            }
          }
        </style>
      </head>
      <body>
        <div id="yt">YT</div>
        <div id="meta">META</div>
        <div id="fb">FB</div>
        <div id="selfref">SR</div>
      </body>
    </html>
    "#;
    let doc = parse_html_sanitized(html);
    let env = MediaEnv::new(800, 600);
    let scene = layout_document_v2(&doc, "", &env);

    let yt_c = ColorRgba { r: 0x0f, g: 0x0f, b: 0x0f, a: 255 };
    let meta_c = ColorRgba { r: 0x18, g: 0x19, b: 0x1a, a: 255 };
    let fb_c = ColorRgba { r: 0x22, g: 0x33, b: 0x44, a: 255 };
    assert_eq!(fill_rects_with_color(&scene, yt_c).len(), 2);
    assert_eq!(fill_rects_with_color(&scene, meta_c).len(), 1);
    assert_eq!(fill_rects_with_color(&scene, fb_c).len(), 1);

    let alt_css = ":root { --fds-BG: #445566; }";
    let scene_alt = layout_document_v2(&doc, alt_css, &env);
    assert_ne!(
        fill_rects_with_color(&scene, meta_c),
        fill_rects_with_color(&scene_alt, meta_c)
    );
    let alt_c = ColorRgba { r: 0x44, g: 0x55, b: 0x66, a: 255 };
    assert_eq!(fill_rects_with_color(&scene_alt, alt_c).len(), 1);
}

#[test]
fn k3_shadow_dom_style_scoping_no_leak_and_var_inheritance() {
    let html = r#"
    <html>
      <head>
        <style>
          :root { --yt-spec-bg: #0f0f0f; }
          div { background: #00ff00; }
        </style>
      </head>
      <body>
        <ytd-card id="host" class="dark">
          <template shadowrootmode="open">
            <style>
              :host(.dark) { background: #102030; }
              .inner { color: #ff2200; background: var(--yt-spec-bg, #ffffff); height: 32px; }
            </style>
            <div id="inside" class="inner"><slot></slot></div>
          </template>
          <span id="slotted">Slotted Video Title</span>
        </ytd-card>
        <div id="outside" class="inner">Outside Box</div>
      </body>
    </html>
    "#;
    let doc = parse_html5(html);
    let env = MediaEnv::new(800, 600);
    let styles = compute_box_styles(&doc, "", &env);
    let scene = layout_document_v2(&doc, "", &env);

    let host_id = find_id(&doc, "host");
    let inside_id = find_id(&doc, "inside");
    let outside_id = find_id(&doc, "outside");
    assert_ne!(host_id, 0);
    assert_ne!(inside_id, 0);
    assert_ne!(outside_id, 0);

    let host_bg = ColorRgba { r: 0x10, g: 0x20, b: 0x30, a: 255 };
    let yt_bg = ColorRgba { r: 0x0f, g: 0x0f, b: 0x0f, a: 255 };
    let doc_green = ColorRgba { r: 0x00, g: 0xff, b: 0x00, a: 255 };
    let shadow_red = ColorRgba { r: 0xff, g: 0x22, b: 0x00, a: 255 };

    assert_eq!(styles[host_id].background, host_bg);
    assert_eq!(styles[inside_id].background, yt_bg);
    assert_eq!(styles[inside_id].color, shadow_red);
    assert_ne!(styles[inside_id].background, doc_green);
    assert_eq!(styles[outside_id].background, doc_green);
    assert_ne!(styles[outside_id].color, shadow_red);

    let has_slotted_text = scene.paint_cmds.iter().any(|cmd| {
        matches!(cmd, PaintCmd::TextRun { text, .. } if text.contains("Slotted Video Title"))
    });
    assert!(has_slotted_text);

    // Imperative attach_shadow + set_inner_html counterfactual.
    let mut doc2 = parse_html_sanitized("<html><body><div id=\"h\"></div><p id=\"p\">Out</p></body></html>");
    let h_id = find_id(&doc2, "h");
    let p_id = find_id(&doc2, "p");
    let sr_id = doc2.attach_shadow(h_id, ShadowMode::Open).unwrap_or(0);
    assert_ne!(sr_id, 0);
    let _ = doc2.set_inner_html(
        sr_id,
        "<style>p { color: #aa11bb; } :host { background: #334455; }</style><p id=\"sp\">In</p>",
    );
    let sp_id = find_id(&doc2, "sp");
    let st2 = compute_box_styles(&doc2, "", &env);
    let imp_purple = ColorRgba { r: 0xaa, g: 0x11, b: 0xbb, a: 255 };
    let imp_host_bg = ColorRgba { r: 0x33, g: 0x44, b: 0x55, a: 255 };
    assert_eq!(st2[h_id].background, imp_host_bg);
    assert_eq!(st2[sp_id].color, imp_purple);
    assert_ne!(st2[p_id].color, imp_purple);
}

#[test]
fn k3_fixed_inside_flex_and_sticky_across_scroll_y() {
    let html = r#"
    <html>
      <body>
        <div style="display: flex; width: 800px; height: 60px;">
          <div style="width: 100px; height: 40px; background: #333333;">Nav</div>
          <div id="fixbar" style="position: fixed; top: 12px; left: 10px; right: 10px; height: 40px; background: #1188ee;">Fixed</div>
        </div>
        <section style="height: 1000px; background: #f8f8f8;">
          <div id="stick" style="position: sticky; top: 20px; height: 50px; background: #ee6611;">Sticky</div>
          <div style="height: 900px;">Body</div>
        </section>
      </body>
    </html>
    "#;
    let doc = parse_html_sanitized(html);
    let fix_c = ColorRgba { r: 0x11, g: 0x88, b: 0xee, a: 255 };
    let stick_c = ColorRgba { r: 0xee, g: 0x66, b: 0x11, a: 255 };

    let env0 = MediaEnv::new(800, 600);
    let s0 = layout_document_v2(&doc, "", &env0);
    let mut env300 = MediaEnv::new(800, 600);
    env300.scroll_y = 300;
    let s300 = layout_document_v2(&doc, "", &env300);
    let mut env2000 = MediaEnv::new(800, 600);
    env2000.scroll_y = 2000;
    let s2000 = layout_document_v2(&doc, "", &env2000);

    let f0 = fill_rects_with_color(&s0, fix_c);
    let f300 = fill_rects_with_color(&s300, fix_c);
    assert_eq!(f0.len(), 1);
    assert_eq!(f0[0].1, RectU32 { x: 10, y: 12, w: 780, h: 40 });
    assert_eq!(f300[0].1.y, 312);
    assert_ne!(f0[0].1.y, f300[0].1.y);

    let st0 = fill_rects_with_color(&s0, stick_c);
    let st300 = fill_rects_with_color(&s300, stick_c);
    let st2000 = fill_rects_with_color(&s2000, stick_c);
    assert_eq!(st0.len(), 1);
    assert_eq!(st0[0].1.y, 60);
    assert_eq!(st300[0].1.y, 320);
    assert_ne!(st0[0].1.y, st300[0].1.y);
    // Clamped to container bottom: section y=60, h=1000 -> max_y = 1060 - 50 = 1010.
    assert_eq!(st2000[0].1.y, 1010);
    assert_ne!(st300[0].1.y, st2000[0].1.y);
}

#[test]
fn k3_nested_z_index_stacking_contexts_and_negative_z() {
    let base_html = r#"
    <html>
      <body>
        <div id="neg" style="position: relative; z-index: -1; width: 100px; height: 20px; background: #0000cc;">Neg</div>
        <div id="norm" style="width: 100px; height: 20px; background: #444444;">Norm</div>
        <div id="parent_a" style="position: relative; z-index: 1; width: 100px; height: 20px; background: #222222;">
          <div id="child_999" style="position: relative; z-index: 999; width: 100px; height: 20px; background: #aa0000;">Trap</div>
        </div>
        <div id="sib_b" style="position: relative; z-index: 2; width: 100px; height: 20px; background: #00bb00;">Front</div>
      </body>
    </html>
    "#;
    let doc = parse_html_sanitized(base_html);
    let env = MediaEnv::new(800, 600);
    let scene = layout_document_v2(&doc, "", &env);

    // Canvas background MUST remain at paint_cmds[0] for cosmic_bridge/bb_render.rs.
    assert!(matches!(scene.paint_cmds.first(), Some(PaintCmd::FillRect { .. })));

    let neg_idx = fill_rects_with_color(&scene, ColorRgba { r: 0x00, g: 0x00, b: 0xcc, a: 255 })[0].0;
    let norm_idx = fill_rects_with_color(&scene, ColorRgba { r: 0x44, g: 0x44, b: 0x44, a: 255 })[0].0;
    let child_idx = fill_rects_with_color(&scene, ColorRgba { r: 0xaa, g: 0x00, b: 0x00, a: 255 })[0].0;
    let sib_idx = fill_rects_with_color(&scene, ColorRgba { r: 0x00, g: 0xbb, b: 0x00, a: 255 })[0].0;

    assert!(0 < neg_idx);
    assert!(neg_idx < norm_idx);
    assert!(norm_idx < child_idx);
    assert!(child_idx < sib_idx);

    // Counterfactual: raising #parent_a to z-index: 3 moves #child_999 in front of #sib_b.
    let flipped = layout_document_v2(&doc, "#parent_a { z-index: 3 !important; }", &env);
    let child_idx_2 = fill_rects_with_color(&flipped, ColorRgba { r: 0xaa, g: 0x00, b: 0x00, a: 255 })[0].0;
    let sib_idx_2 = fill_rects_with_color(&flipped, ColorRgba { r: 0x00, g: 0xbb, b: 0x00, a: 255 })[0].0;
    assert_ne!(child_idx < sib_idx, child_idx_2 < sib_idx_2);
    assert!(sib_idx_2 < child_idx_2);
}

#[test]
fn k3_aspect_ratio_16_9_box_and_img() {
    let html_ar = r#"
    <html>
      <body>
        <div style="width: 320px; aspect-ratio: 16 / 9; background: #112233;"></div>
        <img src="thumb.jpg" style="width: 400px; aspect-ratio: 4 / 3;" />
      </body>
    </html>
    "#;
    let html_no_ar = r#"
    <html>
      <body>
        <div style="width: 320px; background: #112233;"></div>
        <img src="thumb.jpg" style="width: 400px;" />
      </body>
    </html>
    "#;
    let env = MediaEnv::new(800, 600);
    let s_ar = layout_document_v2(&parse_html_sanitized(html_ar), "", &env);
    let s_no = layout_document_v2(&parse_html_sanitized(html_no_ar), "", &env);

    let box_c = ColorRgba { r: 0x11, g: 0x22, b: 0x33, a: 255 };
    let r_ar = fill_rects_with_color(&s_ar, box_c)[0].1;
    let r_no = fill_rects_with_color(&s_no, box_c)[0].1;
    assert_eq!(r_ar.w, 320);
    assert_eq!(r_ar.h, 180);
    assert_ne!(r_ar.h, r_no.h);

    let img_h_ar = s_ar.paint_cmds.iter().find_map(|c| match c {
        PaintCmd::DrawImage { rect, .. } => Some(rect.h),
        _ => None,
    });
    let img_h_no = s_no.paint_cmds.iter().find_map(|c| match c {
        PaintCmd::DrawImage { rect, .. } => Some(rect.h),
        _ => None,
    });
    assert_eq!(img_h_ar, Some(300));
    assert_ne!(img_h_ar, img_h_no);
}

#[test]
fn k3_transform_translate_px_and_pct_without_sibling_reflow() {
    let html_tx = r#"
    <html>
      <body>
        <div style="width: 200px; height: 100px; transform: translate(25px, 50%); background: #123456;"></div>
        <div style="width: 200px; height: 40px; background: #654321;"></div>
      </body>
    </html>
    "#;
    let html_plain = r#"
    <html>
      <body>
        <div style="width: 200px; height: 100px; background: #123456;"></div>
        <div style="width: 200px; height: 40px; background: #654321;"></div>
      </body>
    </html>
    "#;
    let env = MediaEnv::new(800, 600);
    let s_tx = layout_document_v2(&parse_html_sanitized(html_tx), "", &env);
    let s_pl = layout_document_v2(&parse_html_sanitized(html_plain), "", &env);

    let c1 = ColorRgba { r: 0x12, g: 0x34, b: 0x56, a: 255 };
    let c2 = ColorRgba { r: 0x65, g: 0x43, b: 0x21, a: 255 };
    let r1_tx = fill_rects_with_color(&s_tx, c1)[0].1;
    let r1_pl = fill_rects_with_color(&s_pl, c1)[0].1;
    let r2_tx = fill_rects_with_color(&s_tx, c2)[0].1;
    let r2_pl = fill_rects_with_color(&s_pl, c2)[0].1;

    assert_eq!((r1_tx.x, r1_tx.y), (25, 50));
    assert_ne!((r1_tx.x, r1_tx.y), (r1_pl.x, r1_pl.y));
    assert_eq!(r2_tx.y, 100);
    assert_eq!(r2_tx, r2_pl);
}

#[test]
fn k3_overflow_hidden_clip_bounds_and_text_ellipsis() {
    let html_clip = r#"
    <html>
      <body>
        <div id="clipbox" style="width: 120px; height: 40px; overflow: hidden; white-space: nowrap; text-overflow: ellipsis;">
          <div id="wide" style="width: 300px; height: 100px; background: #ff00ff;"></div>
        </div>
        <div id="textbox" style="width: 120px; height: 30px; overflow: hidden; white-space: nowrap; text-overflow: ellipsis;">
          This is a very long YouTube video title that must truncate cleanly
        </div>
      </body>
    </html>
    "#;
    let html_vis = r#"
    <html>
      <body>
        <div id="clipbox" style="width: 120px; height: 40px; overflow: visible; white-space: nowrap;">
          <div id="wide" style="width: 300px; height: 100px; background: #ff00ff;"></div>
        </div>
        <div id="textbox" style="width: 120px; height: 30px; overflow: visible; white-space: nowrap;">
          This is a very long YouTube video title that must truncate cleanly
        </div>
      </body>
    </html>
    "#;
    let doc_clip = parse_html_sanitized(html_clip);
    let doc_vis = parse_html_sanitized(html_vis);
    let env = MediaEnv::new(800, 600);
    let s_clip = layout_document_v2(&doc_clip, "", &env);
    let s_vis = layout_document_v2(&doc_vis, "", &env);

    let clipbox_id = find_id(&doc_clip, "clipbox");
    let wide_id = find_id(&doc_clip, "wide");
    let clipbox_vis_id = find_id(&doc_vis, "clipbox");

    assert_eq!(s_clip.clip_bounds_of(clipbox_id), Some(RectU32 { x: 0, y: 0, w: 120, h: 40 }));
    assert_ne!(s_clip.clip_bounds_of(clipbox_id), s_vis.clip_bounds_of(clipbox_vis_id));

    let mag = ColorRgba { r: 0xff, g: 0x00, b: 0xff, a: 255 };
    let r_clip = fill_rects_with_color(&s_clip, mag)[0].1;
    let r_vis = fill_rects_with_color(&s_vis, mag)[0].1;
    assert_eq!(r_clip, RectU32 { x: 0, y: 0, w: 120, h: 40 });
    assert_ne!(r_clip, r_vis);

    let hit_clip = s_clip.hit_regions.iter().find(|h| h.node_id == wide_id);
    assert!(hit_clip.is_some_and(|h| h.w <= 120 && h.h <= 40));

    let txt_clip = s_clip.paint_cmds.iter().find_map(|c| match c {
        PaintCmd::TextRun { text, font_size, bold, .. } => Some((text.clone(), *font_size, *bold)),
        _ => None,
    });
    let txt_vis = s_vis.paint_cmds.iter().find_map(|c| match c {
        PaintCmd::TextRun { text, .. } => Some(text.clone()),
        _ => None,
    });
    let (t_clip, fs, bold) = txt_clip.unwrap_or_else(|| (String::new(), 16, false));
    assert!(t_clip.ends_with("..."));
    assert!(text_width_px(&t_clip, fs, bold) <= 120);
    assert_ne!(Some(t_clip), txt_vis);
}
