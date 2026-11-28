//! Pure-integer fixed-point CSS layout scene, hit testing, and intrinsic measurement.

pub use crate::css_parse::ColorRgba;
use crate::css_flex::{layout_children_block, LayoutCtx};
use crate::css_parse::{compute_style, parse_stylesheet, ComputedStyle, CssRule, Display, FlexDir};
use crate::html_dom::{Document, NodeId, NodeKind};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RectU32 {
    pub x: u32,
    pub y: u32,
    pub w: u32,
    pub h: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PaintCmd {
    FillRect {
        rect: RectU32,
        color: ColorRgba,
        radius: u32,
    },
    StrokeRect {
        rect: RectU32,
        color: ColorRgba,
        radius: u32,
    },
    TextRun {
        x: u32,
        y: u32,
        text: String,
        color: ColorRgba,
        font_size: u32,
        bold: bool,
    },
    DrawImage {
        rect: RectU32,
        src: String,
        alt: String,
        radius: u32,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HitRegion {
    pub node_id: NodeId,
    pub x: u32,
    pub y: u32,
    pub w: u32,
    pub h: u32,
    pub role: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LayoutScene {
    pub viewport_w: u32,
    pub viewport_h: u32,
    pub content_h: u32,
    pub paint_cmds: Vec<PaintCmd>,
    pub hit_regions: Vec<HitRegion>,
    pub clip_bounds: Vec<(NodeId, RectU32)>,
}

impl LayoutScene {
    pub fn hit_test(&self, x: u32, y: u32) -> Option<NodeId> {
        for region in self.hit_regions.iter().rev() {
            let x2 = region.x.saturating_add(region.w);
            let y2 = region.y.saturating_add(region.h);
            if x >= region.x && x < x2 && y >= region.y && y < y2 {
                return Some(region.node_id);
            }
        }
        None
    }

    pub fn bounds_of(&self, node_id: NodeId) -> Option<(u32, u32, u32, u32)> {
        self.hit_regions
            .iter()
            .find(|r| r.node_id == node_id)
            .map(|r| (r.x, r.y, r.w, r.h))
    }

    pub fn clip_bounds_of(&self, node_id: NodeId) -> Option<RectU32> {
        self.clip_bounds
            .iter()
            .find(|(id, _)| *id == node_id)
            .map(|(_, r)| *r)
    }
}

pub fn rect_intersect(a: RectU32, b: RectU32) -> Option<RectU32> {
    let x0 = a.x.max(b.x);
    let y0 = a.y.max(b.y);
    let x1 = a.x.saturating_add(a.w).min(b.x.saturating_add(b.w));
    let y1 = a.y.saturating_add(a.h).min(b.y.saturating_add(b.h));
    if x1 <= x0 || y1 <= y0 {
        None
    } else {
        Some(RectU32 { x: x0, y: y0, w: x1.saturating_sub(x0), h: y1.saturating_sub(y0) })
    }
}

pub fn compute_layout(
    doc: &Document,
    stylesheet: &str,
    viewport_w: u32,
    viewport_h: u32,
) -> LayoutScene {
    let mut combined_css = String::new();
    for block in &doc.styles {
        combined_css.push_str(block);
        combined_css.push('\n');
    }
    combined_css.push_str(stylesheet);
    let rules = parse_stylesheet(&combined_css);

    let mut scene = LayoutScene {
        viewport_w,
        viewport_h,
        content_h: 0,
        paint_cmds: Vec::new(),
        hit_regions: Vec::new(),
        clip_bounds: Vec::new(),
    };
    scene.paint_cmds.push(PaintCmd::FillRect {
        rect: RectU32 { x: 0, y: 0, w: viewport_w, h: viewport_h },
        color: ColorRgba::WHITE,
        radius: 0,
    });

    let root_style = ComputedStyle::default();
    let area = RectU32 { x: 0, y: 0, w: viewport_w, h: viewport_h };
    let mut ctx = LayoutCtx { doc, rules: &rules, scene: &mut scene };
    let total_h = layout_children_block(&mut ctx, doc.root, &root_style, area, 0);
    scene.content_h = total_h.max(viewport_h);
    scene
}

fn char_advance(font_size: u32) -> u32 {
    font_size.saturating_mul(6).checked_div(10).unwrap_or(8).max(6)
}

fn line_height(font_size: u32) -> u32 {
    font_size.saturating_add(6)
}

pub fn measure_text(text: &str, font_size: u32, max_w: u32) -> (u32, u32) {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return (0, 0);
    }
    let adv = char_advance(font_size);
    let len = trimmed.chars().count() as u32;
    let raw_w = len.saturating_mul(adv);
    let cap = max_w.max(adv);
    if raw_w <= cap {
        return (raw_w, line_height(font_size));
    }
    let chars_per_line = cap.checked_div(adv).unwrap_or(1).max(1);
    let lines = len
        .saturating_add(chars_per_line.saturating_sub(1))
        .checked_div(chars_per_line)
        .unwrap_or(1)
        .max(1);
    (cap, lines.saturating_mul(line_height(font_size)))
}

pub fn measure_node(
    doc: &Document,
    id: NodeId,
    parent_style: &ComputedStyle,
    rules: &[CssRule],
    avail_w: u32,
    depth: usize,
) -> (u32, u32, ComputedStyle) {
    if depth > 48 {
        return (0, 0, *parent_style);
    }
    let Some(node) = doc.node(id) else {
        return (0, 0, *parent_style);
    };
    match &node.kind {
        NodeKind::Document => (avail_w, 0, *parent_style),
        NodeKind::Text(t) => {
            let (tw, th) = measure_text(t, parent_style.font_size, avail_w);
            (tw, th, *parent_style)
        }
        NodeKind::Element(el) => {
            let st = compute_style(el, parent_style, rules);
            if st.display == Display::None {
                return (0, 0, st);
            }
            let h_pad = st.padding.left.saturating_add(st.padding.right);
            let v_pad = st.padding.top.saturating_add(st.padding.bottom);
            let h_mar = st.margin.left.saturating_add(st.margin.right);
            let box_w = st.width.unwrap_or_else(|| avail_w.saturating_sub(h_mar));
            let inner_w = box_w.saturating_sub(h_pad);
            if el.tag == "input" || el.tag == "textarea" {
                return (st.width.unwrap_or(220), st.height.unwrap_or(30), st);
            }
            let mut content_w: u32 = 0;
            let mut content_h: u32 = 0;
            let mut visible_count: u32 = 0;
            for &cid in &node.children {
                let (cw, ch, cst) =
                    measure_node(doc, cid, &st, rules, inner_w, depth.saturating_add(1));
                if cst.display == Display::None || (cw == 0 && ch == 0) {
                    continue;
                }
                let cm_w = cw.saturating_add(cst.margin.left).saturating_add(cst.margin.right);
                let cm_h = ch.saturating_add(cst.margin.top).saturating_add(cst.margin.bottom);
                if st.display == Display::Flex && st.flex_direction == FlexDir::Row {
                    if visible_count > 0 {
                        content_w = content_w.saturating_add(st.gap);
                    }
                    content_w = content_w.saturating_add(cm_w);
                    content_h = content_h.max(cm_h);
                } else {
                    if st.display == Display::Flex && visible_count > 0 {
                        content_h = content_h.saturating_add(st.gap);
                    }
                    content_w = content_w.max(cm_w);
                    content_h = content_h.saturating_add(cm_h);
                }
                visible_count = visible_count.saturating_add(1);
            }
            let final_w = if let Some(explicit_w) = st.width {
                explicit_w
            } else if el.tag == "button" || el.tag == "a" || el.tag == "span" {
                content_w.saturating_add(h_pad).min(avail_w)
            } else {
                box_w
            };
            let final_h = st.height.unwrap_or_else(|| content_h.saturating_add(v_pad));
            (final_w, final_h, st)
        }
    }
}
