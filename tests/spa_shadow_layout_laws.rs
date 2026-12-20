//! Counterfactual laws for inert <template>, Shadow DOM flat-tree slot inheritance,
//! :host / ::slotted scoping, custom element Grid/Flexbox layout, hidden collapse, and
//! WHATWG script execution ordering.

use blindbrowser::css_cascade::{DisplayV2, MediaEnv};
use blindbrowser::css_grid_table::layout_document_v2;
use blindbrowser::css_layout::{compute_layout, ColorRgba, PaintCmd};
use blindbrowser::css_measure::compute_box_styles;
use blindbrowser::html5_tree::parse_html5;
use blindbrowser::html_dom::{assign_slots, Document, NodeId, ScriptExecMode, ShadowMode};

fn has_fill_color(cmds: &[PaintCmd], target: ColorRgba) -> bool {
    cmds.iter()
        .any(|c| matches!(c, PaintCmd::FillRect { color, .. } if *color == target))
}

fn has_text_run(cmds: &[PaintCmd], needle: &str) -> bool {
    cmds.iter()
        .any(|c| matches!(c, PaintCmd::TextRun { text, .. } if text.contains(needle)))
}

fn has_image_src(cmds: &[PaintCmd], needle: &str) -> bool {
    cmds.iter()
        .any(|c| matches!(c, PaintCmd::DrawImage { src, .. } if src.contains(needle)))
}

fn find_first_tag(doc: &Document, root: NodeId, tag: &str) -> Option<NodeId> {
    let node = doc.node(root)?;
    if doc.element(root).is_some_and(|e| e.tag == tag) {
        return Some(root);
    }
    for &cid in &node.children {
        if let Some(found) = find_first_tag(doc, cid, tag) {
            return Some(found);
        }
    }
    if let Some(sr) = node.shadow_root {
        if let Some(found) = find_first_tag(doc, sr, tag) {
            return Some(found);
        }
    }
    None
}

#[test]
fn template_inert_quarantine_and_stamp_counterfactual() {
    let html = r#"<!doctype html><html><body>
      <template id="card-tpl">
        <style>.card-title { color: #ff2200; } div { background: #123456; }</style>
        <div id="tpl-inner" class="card-title">
          <img src="https://example.com/thumb.jpg" alt="Thumb"/>
          <a href="https://example.com/watch">Watch Video</a>
        </div>
        <script>window.__tpl_executed = 1;</script>
      </template>
      <yt-card id="host"></yt-card>
      <div id="outer-box" class="card-title">Outer Box</div>
    </body></html>"#;

    let mut doc = parse_html5(html);
    let tpl_id = doc.get_element_by_id("card-tpl").expect("template element");
    assert!(
        doc.node(tpl_id).is_some_and(|n| n.children.is_empty()),
        "regular <template> children must remain empty in off-tree DocumentFragment"
    );
    let frag = doc.template_content(tpl_id).expect("template_content fragment");
    assert!(doc.is_template_fragment(frag));
    assert_eq!(doc.get_element_by_id("tpl-inner"), None);
    assert_eq!(doc.query_selector("#tpl-inner"), None);
    assert!(doc.scripts.is_empty(), "inert <template> script must not register");
    assert!(doc.script_tags.is_empty(), "inert <template> script_tags must stay empty");
    assert!(doc.styles.is_empty(), "inert <template> style must not pollute doc.styles");
    assert!(!doc.text_content(doc.root).contains("Watch Video"));
    assert!(!doc.text_content(doc.root).contains(".card-title"));

    let tpl_html = doc.get_inner_html(tpl_id);
    assert!(tpl_html.contains("Watch Video"));
    assert!(tpl_html.contains(".card-title"));

    let env = MediaEnv::new(800, 600);
    let inert_v2 = layout_document_v2(&doc, "", &env);
    let inert_v1 = compute_layout(&doc, "", 800, 600);
    let tpl_bg = ColorRgba { r: 0x12, g: 0x34, b: 0x56, a: 255 };
    let tpl_fg = ColorRgba { r: 0xff, g: 0x22, b: 0x00, a: 255 };
    assert!(!has_fill_color(&inert_v2.paint_cmds, tpl_bg));
    assert!(!has_text_run(&inert_v2.paint_cmds, "Watch Video"));
    assert!(!has_image_src(&inert_v2.paint_cmds, "thumb.jpg"));
    assert!(!has_text_run(&inert_v1.paint_cmds, "Watch Video"));

    let outer_id = doc.get_element_by_id("outer-box").expect("outer-box");
    let inert_styles = compute_box_styles(&doc, "", &env);
    assert_ne!(inert_styles[outer_id].color, tpl_fg);
    assert_ne!(inert_styles[outer_id].background, tpl_bg);

    // Stamp template.content into <yt-card>'s ShadowRoot.
    let host_id = doc.get_element_by_id("host").expect("host");
    let sr_id = doc.attach_shadow(host_id, ShadowMode::Open).expect("attach_shadow");
    let cloned = doc.clone_subtree(frag).expect("clone_subtree");
    assert!(doc.append_child(sr_id, cloned), "append cloned template fragment");

    let stamped_v2 = layout_document_v2(&doc, "", &env);
    let stamped_v1 = compute_layout(&doc, "", 800, 600);
    assert_ne!(stamped_v2.paint_cmds, inert_v2.paint_cmds);
    assert_ne!(stamped_v1.paint_cmds, inert_v1.paint_cmds);
    assert!(has_fill_color(&stamped_v2.paint_cmds, tpl_bg));
    assert!(has_text_run(&stamped_v2.paint_cmds, "Watch Video"));
    assert!(has_image_src(&stamped_v2.paint_cmds, "thumb.jpg"));
    assert!(has_text_run(&stamped_v1.paint_cmds, "Watch Video"));

    // Outer DOM still stays immune to ShadowRoot's cloned <style>.
    let stamped_styles = compute_box_styles(&doc, "", &env);
    assert_ne!(stamped_styles[outer_id].color, tpl_fg);
    assert_ne!(stamped_styles[outer_id].background, tpl_bg);
}

#[test]
fn shadow_slot_projection_fallback_and_inheritance_laws() {
    // Keep <yt-card> free of inter-element whitespace so default <slot> assigns only #proj-body
    // (per WHATWG DOM Sec. 4.2.2.3, Text nodes inside a shadow host are slottables).
    let html = concat!(
        "<!doctype html><html><body>",
        "<yt-card id=\"card\">",
        "<template shadowrootmode=\"open\">",
        "<style>",
        ".slot-header { --badge-bg: #224466; color: #aa1122; font-size: 22px; font-weight: bold; }",
        ".slot-header ::slotted(.title) { border-radius: 7px; }",
        "</style>",
        "<div class=\"slot-header\"><slot name=\"title\">Fallback Title</slot></div>",
        "<div class=\"slot-body\"><slot>Default Fallback</slot></div>",
        "<div class=\"slot-empty\"><slot name=\"missing\">Missing Slot Fallback</slot></div>",
        "</template>",
        "<span id=\"proj-title\" slot=\"title\" class=\"title\" ",
        "style=\"background: var(--badge-bg, #000000);\">Projected Title</span>",
        "<p id=\"proj-body\">Projected Body</p>",
        "</yt-card>",
        "</body></html>",
    );

    let mut doc = parse_html5(html);
    let card_id = doc.get_element_by_id("card").expect("card");
    let sr_id = doc.shadow_root_of(card_id).expect("shadow root");
    let proj_title = doc.get_element_by_id("proj-title").expect("proj-title");
    let proj_body = doc.get_element_by_id("proj-body").expect("proj-body");

    let mut slots = Vec::new();
    if let Some(sr_node) = doc.node(sr_id) {
        for &cid in &sr_node.children {
            if let Some(sid) = find_first_tag(&doc, cid, "slot") {
                slots.push(sid);
            }
        }
    }
    assert_eq!(slots.len(), 3);
    assert_eq!(doc.slot_assigned_nodes(slots[0]), vec![proj_title]);
    assert_eq!(doc.slot_assigned_nodes(slots[1]), vec![proj_body]);
    let missing_nodes = doc.slot_assigned_nodes(slots[2]);
    assert_eq!(missing_nodes.len(), 1);
    assert_eq!(doc.text_content(missing_nodes[0]), "Missing Slot Fallback");

    let env = MediaEnv::new(800, 600);
    let styles = compute_box_styles(&doc, "", &env);
    let inherited_red = ColorRgba { r: 0xaa, g: 0x11, b: 0x22, a: 255 };
    let var_bg = ColorRgba { r: 0x22, g: 0x44, b: 0x66, a: 255 };
    assert_eq!(styles[proj_title].color, inherited_red);
    assert_eq!(styles[proj_title].font_size, 22);
    assert!(styles[proj_title].font_bold);
    assert_eq!(styles[proj_title].background, var_bg);
    assert_eq!(styles[proj_title].border_radius, 7);

    let scene = layout_document_v2(&doc, "", &env);
    assert!(has_text_run(&scene.paint_cmds, "Projected Title"));
    assert!(has_text_run(&scene.paint_cmds, "Projected Body"));
    assert!(has_text_run(&scene.paint_cmds, "Missing Slot Fallback"));
    assert!(!has_text_run(&scene.paint_cmds, "Fallback Title"));
    assert!(!has_text_run(&scene.paint_cmds, "Default Fallback"));

    // Counterfactual: removing slot="title" reveals the <slot name="title"> fallback text.
    assert!(doc.remove_attr(proj_title, "slot"), "remove slot attr");
    assign_slots(&mut doc, card_id);
    let fallback_scene = layout_document_v2(&doc, "", &env);
    assert_ne!(fallback_scene.paint_cmds, scene.paint_cmds);
    assert!(has_text_run(&fallback_scene.paint_cmds, "Fallback Title"));
}

#[test]
fn shadow_host_combinators_and_scoping_isolation() {
    let html = r#"<!doctype html><html>
      <head>
        <style>
          .inner { background: #00ff00; color: #001122; }
        </style>
      </head>
      <body>
        <yt-panel id="panel-dark" class="dark">
          <template shadowrootmode="open">
            <style>
              :host { background: #101010; }
              :host(.dark) { background: #203040; }
              :host(.dark) .inner { color: #ffaa00; height: 24px; }
              :host(.dark) > .direct { background: #445566; height: 20px; }
            </style>
            <div id="direct-dark" class="direct">Direct</div>
            <div><span id="inner-dark" class="inner">Dark Inner</span></div>
          </template>
        </yt-panel>
        <yt-panel id="panel-light">
          <template shadowrootmode="open">
            <style>
              :host { background: #101010; }
              :host(.dark) { background: #203040; }
              :host(.dark) .inner { color: #ffaa00; height: 24px; }
              :host(.dark) > .direct { background: #445566; height: 20px; }
            </style>
            <div id="direct-light" class="direct">Direct</div>
            <div><span id="inner-light" class="inner">Light Inner</span></div>
          </template>
        </yt-panel>
        <div id="outside" class="inner">Outside</div>
      </body>
    </html>"#;

    let doc = parse_html5(html);
    let env = MediaEnv::new(800, 600);
    let styles = compute_box_styles(&doc, "", &env);

    let panel_dark = doc.get_element_by_id("panel-dark").expect("panel-dark");
    let panel_light = doc.get_element_by_id("panel-light").expect("panel-light");
    let inner_dark = doc.get_element_by_id("inner-dark").expect("inner-dark");
    let inner_light = doc.get_element_by_id("inner-light").expect("inner-light");
    let direct_dark = doc.get_element_by_id("direct-dark").expect("direct-dark");
    let direct_light = doc.get_element_by_id("direct-light").expect("direct-light");
    let outside = doc.get_element_by_id("outside").expect("outside");

    let bg_base = ColorRgba { r: 0x10, g: 0x10, b: 0x10, a: 255 };
    let bg_dark = ColorRgba { r: 0x20, g: 0x30, b: 0x40, a: 255 };
    let fg_dark = ColorRgba { r: 0xff, g: 0xaa, b: 0x00, a: 255 };
    let bg_direct = ColorRgba { r: 0x44, g: 0x55, b: 0x66, a: 255 };
    let bg_outer = ColorRgba { r: 0x00, g: 0xff, b: 0x00, a: 255 };

    assert_eq!(styles[panel_dark].background, bg_dark);
    assert_eq!(styles[panel_light].background, bg_base);
    assert_ne!(styles[panel_dark].background, styles[panel_light].background);

    assert_eq!(styles[inner_dark].color, fg_dark);
    assert_ne!(styles[inner_light].color, fg_dark);
    assert_eq!(styles[direct_dark].background, bg_direct);
    assert_ne!(styles[direct_light].background, bg_direct);

    // Outer stylesheet does not pierce shadow boundary, and shadow rules stay out of outer DOM.
    assert_ne!(styles[inner_dark].background, bg_outer);
    assert_eq!(styles[outside].background, bg_outer);
    assert_ne!(styles[outside].color, fg_dark);
}

#[test]
fn custom_elements_grid_flex_and_hidden_collapse() {
    let html = r#"<!doctype html><html><body>
      <div id="grid" style="display: grid; grid-template-columns: 1fr 1fr; gap: 12px;">
        <yt-card id="c1">
          <template shadowrootmode="open">
            <div style="display: flex; flex-direction: row; gap: 8px;">
              <yt-badge style="background: #112233; width: 40px; height: 24px;">A</yt-badge>
              <yt-badge style="background: #223344; width: 40px; height: 24px;">B</yt-badge>
            </div>
          </template>
        </yt-card>
        <yt-card id="c2" hidden>
          <template shadowrootmode="open">
            <div style="background: #ee2244; width: 120px; height: 40px;">Hidden Card</div>
          </template>
        </yt-card>
      </div>
    </body></html>"#;

    let mut doc = parse_html5(html);
    let env = MediaEnv::new(800, 600);
    let c1 = doc.get_element_by_id("c1").expect("c1");
    let c2 = doc.get_element_by_id("c2").expect("c2");

    let styles = compute_box_styles(&doc, "", &env);
    assert_ne!(styles[c1].display, DisplayV2::None);
    assert_eq!(styles[c2].display, DisplayV2::None);

    let hidden_v2 = layout_document_v2(&doc, "", &env);
    let hidden_v1 = compute_layout(&doc, "", 800, 600);
    let hidden_red = ColorRgba { r: 0xee, g: 0x22, b: 0x44, a: 255 };
    assert!(!has_fill_color(&hidden_v2.paint_cmds, hidden_red));
    assert!(!has_text_run(&hidden_v2.paint_cmds, "Hidden Card"));
    assert!(!has_text_run(&hidden_v1.paint_cmds, "Hidden Card"));
    assert!(has_text_run(&hidden_v2.paint_cmds, "A"));
    assert!(has_text_run(&hidden_v1.paint_cmds, "A"));

    // Counterfactual: un-hiding c2 materializes both its box and painted content.
    assert!(doc.remove_attr(c2, "hidden"), "remove hidden");
    let shown_v2 = layout_document_v2(&doc, "", &env);
    let shown_v1 = compute_layout(&doc, "", 800, 600);
    assert_ne!(shown_v2.paint_cmds, hidden_v2.paint_cmds);
    assert_ne!(shown_v1.paint_cmds, hidden_v1.paint_cmds);
    assert!(has_fill_color(&shown_v2.paint_cmds, hidden_red));
    assert!(has_text_run(&shown_v2.paint_cmds, "Hidden Card"));
    assert!(has_text_run(&shown_v1.paint_cmds, "Hidden Card"));
}

#[test]
fn script_exec_modes_and_defer_ordering_laws() {
    let html_defer = r#"<!doctype html><html><head>
      <script src="/defer1.js" defer></script>
      <script>window.c1 = 1;</script>
      <script src="/async.js" async></script>
      <script src="/defer2.js" defer></script>
      <script src="/classic.js"></script>
      <script type="application/json">{"x":1}</script>
      <template><script>window.inert = 1;</script><script src="/inert.js" defer></script></template>
    </head><body></body></html>"#;

    let doc_defer = parse_html5(html_defer);
    assert_eq!(doc_defer.script_tags.len(), 5);
    assert_eq!(
        doc_defer.script_exec_modes,
        vec![
            ScriptExecMode::Defer,
            ScriptExecMode::Classic,
            ScriptExecMode::Async,
            ScriptExecMode::Defer,
            ScriptExecMode::Classic,
        ]
    );
    assert_eq!(doc_defer.ordered_script_indices(), vec![1, 2, 4, 0, 3]);

    let html_classic = html_defer.replacen(" defer>", ">", 1);
    let doc_classic = parse_html5(&html_classic);
    assert_ne!(
        doc_defer.ordered_script_indices(),
        doc_classic.ordered_script_indices()
    );
    assert_eq!(doc_classic.ordered_script_indices(), vec![0, 1, 2, 4, 3]);
}
