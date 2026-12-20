//! Block and Flexbox positioning pass emitting PaintCmds and HitRegions.

use crate::css_layout::{measure_node, measure_text, HitRegion, LayoutScene, PaintCmd, RectU32};
use crate::css_parse::{Align, ComputedStyle, CssRule, Display, FlexDir, Justify};
use crate::html_dom::{composed_children, Document, NodeId, NodeKind};

pub struct LayoutCtx<'a> {
    pub doc: &'a Document,
    pub rules: &'a [CssRule],
    pub scene: &'a mut LayoutScene,
}

pub fn layout_children_block(
    ctx: &mut LayoutCtx<'_>,
    parent_id: NodeId,
    parent_style: &ComputedStyle,
    area: RectU32,
    depth: usize,
) -> u32 {
    if depth > 48 {
        return 0;
    }
    if ctx.doc.node(parent_id).is_none() {
        return 0;
    }
    let mut cursor_y = area.y;
    for cid in composed_children(ctx.doc, parent_id) {
        let slot = RectU32 { x: area.x, y: cursor_y, w: area.w, h: area.h };
        let h = layout_node(ctx, cid, parent_style, slot, None, depth.saturating_add(1));
        cursor_y = cursor_y.saturating_add(h);
    }
    cursor_y.saturating_sub(area.y)
}

fn layout_node(
    ctx: &mut LayoutCtx<'_>,
    id: NodeId,
    parent_style: &ComputedStyle,
    area: RectU32,
    forced_size: Option<(u32, u32)>,
    depth: usize,
) -> u32 {
    if depth > 48 {
        return 0;
    }
    let Some(node) = ctx.doc.node(id) else {
        return 0;
    };
    match &node.kind {
        NodeKind::Document | NodeKind::Comment(_) => 0,
        NodeKind::Text(t) => {
            let trimmed = t.trim();
            if trimmed.is_empty() {
                return 0;
            }
            let (_, th) = measure_text(trimmed, parent_style.font_size, area.w);
            ctx.scene.paint_cmds.push(PaintCmd::TextRun {
                x: area.x,
                y: area.y,
                text: trimmed.to_string(),
                color: parent_style.color,
                font_size: parent_style.font_size,
                bold: parent_style.font_bold,
            });
            th
        }
        NodeKind::Element(el) => {
            let (meas_w, meas_h, st) = measure_node(ctx.doc, id, parent_style, ctx.rules, area.w, depth);
            if st.display == Display::None {
                return 0;
            }
            let (box_w, box_h) = forced_size.unwrap_or((meas_w, meas_h));
            let bx = area.x.saturating_add(st.margin.left);
            let by = area.y.saturating_add(st.margin.top);
            let rect = RectU32 { x: bx, y: by, w: box_w, h: box_h };
            if st.background.a > 0 {
                ctx.scene.paint_cmds.push(PaintCmd::FillRect { rect, color: st.background, radius: st.border_radius });
            }
            if let Some(bc) = st.border_color {
                ctx.scene.paint_cmds.push(PaintCmd::StrokeRect { rect, color: bc, radius: st.border_radius });
            }
            ctx.scene.hit_regions.push(HitRegion {
                node_id: id,
                x: bx,
                y: by,
                w: box_w,
                h: box_h,
                raw_x: bx as f32,
                raw_y: by as f32,
                raw_w: box_w as f32,
                raw_h: box_h as f32,
                role: role_for_tag(&el.tag),
            });
            let inner = RectU32 {
                x: bx.saturating_add(st.padding.left),
                y: by.saturating_add(st.padding.top),
                w: box_w.saturating_sub(st.padding.left).saturating_sub(st.padding.right),
                h: box_h.saturating_sub(st.padding.top).saturating_sub(st.padding.bottom),
            };
            if el.tag == "input" || el.tag == "textarea" {
                let txt = if !el.value.is_empty() {
                    el.value.as_str()
                } else {
                    ctx.doc.get_attr(id, "placeholder").unwrap_or("")
                };
                if !txt.is_empty() {
                    ctx.scene.paint_cmds.push(PaintCmd::TextRun {
                        x: inner.x,
                        y: inner.y,
                        text: txt.to_string(),
                        color: st.color,
                        font_size: st.font_size,
                        bold: st.font_bold,
                    });
                }
            } else if st.display == Display::Flex {
                layout_flex(ctx, id, &st, inner, depth);
            } else {
                let _ = layout_children_block(ctx, id, &st, inner, depth);
            }
            box_h.saturating_add(st.margin.top).saturating_add(st.margin.bottom)
        }
    }
}

fn layout_flex(
    ctx: &mut LayoutCtx<'_>,
    parent_id: NodeId,
    st: &ComputedStyle,
    inner: RectU32,
    depth: usize,
) {
    if ctx.doc.node(parent_id).is_none() {
        return;
    }
    let mut items: Vec<(NodeId, u32, u32, ComputedStyle)> = Vec::new();
    for cid in composed_children(ctx.doc, parent_id) {
        let (cw, ch, cst) = measure_node(ctx.doc, cid, st, ctx.rules, inner.w, depth.saturating_add(1));
        if cst.display != Display::None && (cw > 0 || ch > 0) {
            items.push((cid, cw, ch, cst));
        }
    }
    if items.is_empty() {
        return;
    }
    let count = items.len() as u32;
    let gap_total = st.gap.saturating_mul(count.saturating_sub(1));
    if st.flex_direction == FlexDir::Row {
        let sum_w: u32 = items.iter().fold(0u32, |acc, (_, w, _, cst)| {
            acc.saturating_add(*w).saturating_add(cst.margin.left).saturating_add(cst.margin.right)
        });
        let free = inner.w.saturating_sub(sum_w.saturating_add(gap_total));
        let (off_x, extra_gap) = justify_offsets(st.justify_content, free, count);
        let mut cx = inner.x.saturating_add(off_x);
        for (cid, cw, ch, cst) in items {
            let cy = align_offset(st.align_items, inner.y, inner.h, ch);
            let fh = if st.align_items == Align::Stretch && cst.height.is_none() { inner.h.max(ch) } else { ch };
            let slot = RectU32 { x: cx, y: cy, w: cw, h: fh };
            let _ = layout_node(ctx, cid, st, slot, Some((cw, fh)), depth.saturating_add(1));
            cx = cx.saturating_add(cw).saturating_add(cst.margin.left).saturating_add(cst.margin.right).saturating_add(st.gap).saturating_add(extra_gap);
        }
    } else {
        let sum_h: u32 = items.iter().fold(0u32, |acc, (_, _, h, cst)| {
            acc.saturating_add(*h).saturating_add(cst.margin.top).saturating_add(cst.margin.bottom)
        });
        let free = inner.h.saturating_sub(sum_h.saturating_add(gap_total));
        let (off_y, extra_gap) = justify_offsets(st.justify_content, free, count);
        let mut cy = inner.y.saturating_add(off_y);
        for (cid, cw, ch, cst) in items {
            let cx = align_offset(st.align_items, inner.x, inner.w, cw);
            let fw = if st.align_items == Align::Stretch && cst.width.is_none() { inner.w } else { cw };
            let slot = RectU32 { x: cx, y: cy, w: fw, h: ch };
            let _ = layout_node(ctx, cid, st, slot, Some((fw, ch)), depth.saturating_add(1));
            cy = cy.saturating_add(ch).saturating_add(cst.margin.top).saturating_add(cst.margin.bottom).saturating_add(st.gap).saturating_add(extra_gap);
        }
    }
}

fn justify_offsets(justify: Justify, free: u32, count: u32) -> (u32, u32) {
    match justify {
        Justify::Start => (0, 0),
        Justify::Center => (free.checked_div(2).unwrap_or(0), 0),
        Justify::End => (free, 0),
        Justify::SpaceBetween => {
            if count > 1 {
                (0, free.checked_div(count.saturating_sub(1)).unwrap_or(0))
            } else {
                (0, 0)
            }
        }
    }
}

fn align_offset(align: Align, base: u32, cross_avail: u32, item_cross: u32) -> u32 {
    match align {
        Align::Start | Align::Stretch => base,
        Align::Center => base.saturating_add(cross_avail.saturating_sub(item_cross).checked_div(2).unwrap_or(0)),
        Align::End => base.saturating_add(cross_avail.saturating_sub(item_cross)),
    }
}

fn role_for_tag(tag: &str) -> String {
    match tag {
        "button" => "button".to_string(),
        "input" | "textarea" | "select" => "input".to_string(),
        "a" => "link".to_string(),
        "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => "heading".to_string(),
        _ => tag.to_string(),
    }
}
