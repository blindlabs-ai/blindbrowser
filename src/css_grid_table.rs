//! Multi-mode V2 layout engine: Word-Wrap Inline, Block, Flexbox, CSS Grid, Table, SVG, z-index.

pub use crate::css_measure::{
    char_advance_v2, compute_box_styles, resolve_grid_tracks, wrap_text_lines, wrap_text_lines_pre,
};

use crate::css_cascade::{
    AlignV2, DisplayV2, FlexDirV2, JustifyV2, MediaEnv, PositionV2, StyleV2, TextAlign,
};
use crate::css_flex_table::{layout_flex, layout_grid, layout_table};
use crate::css_layout::{ColorRgba, HitRegion, LayoutScene, PaintCmd, RectU32};
use crate::css_measure::{measure_v2, measure_v2_ex, text_width_px, wrap_text_lines_styled};
use crate::html_dom::{Document, NodeId, NodeKind};
use crate::svg_canvas::compile_svg_element_with_color;

pub(crate) struct Ctx<'a> {
    pub(crate) doc: &'a Document,
    pub(crate) styles: Vec<StyleV2>,
    pub(crate) env: &'a MediaEnv,
    paints: Vec<(i32, usize, PaintCmd)>,
    hits: Vec<(i32, usize, HitRegion)>,
    seq: usize,
}

impl Ctx<'_> {
    pub(crate) fn style(&self, id: NodeId) -> &StyleV2 {
        self.styles.get(id).or_else(|| self.styles.first()).unwrap_or(&DEFAULT_STYLE)
    }

    pub(crate) fn push_paint(&mut self, z: i32, cmd: PaintCmd) {
        self.paints.push((z, self.seq, cmd));
        self.seq = self.seq.saturating_add(1);
    }

    pub(crate) fn push_hit(&mut self, z: i32, hit: HitRegion) {
        self.hits.push((z, self.seq, hit));
        self.seq = self.seq.saturating_add(1);
    }
}

static DEFAULT_STYLE: StyleV2 = StyleV2 {
    display: DisplayV2::Block, inline_flex: false, position: PositionV2::Static, top: None,
    left: None, right: None, bottom: None, z_index: 0, flex_dir: FlexDirV2::Row, flex_wrap: false, flex_grow: 0,
    flex_shrink: 1, flex_basis: None, justify: JustifyV2::Start, align: AlignV2::Stretch,
    row_gap: 0, col_gap: 0, grid_cols: Vec::new(), grid_col_span: 1, margin: [0; 4],
    margin_auto_x: false, margin_left_auto: false, margin_right_auto: false, padding: [0; 4],
    width: None, fit_content: false, height: None, max_width: None,
    min_width: None, min_height: None, background: ColorRgba::TRANSPARENT, bg_clip_text: false, color: ColorRgba::BLACK,
    border_color: None, border_radius: 0, font_size: 16, line_height: 22, line_height_mult: None,
    font_bold: false, text_align: TextAlign::Left, preserve_newlines: false, nowrap: false,
    custom_vars: std::collections::BTreeMap::new(),
};

fn find_canvas_bg(ctx: &Ctx<'_>) -> ColorRgba {
    for want in ["body", "html"] {
        for n in &ctx.doc.nodes {
            if let NodeKind::Element(el) = &n.kind {
                if el.tag == want {
                    let bg = ctx.style(n.id).background;
                    if bg.a > 0 { return bg; }
                }
            }
        }
    }
    ColorRgba::WHITE
}

pub fn layout_document_v2(doc: &Document, stylesheet: &str, env: &MediaEnv) -> LayoutScene {
    let styles = compute_box_styles(doc, stylesheet, env);
    let mut ctx = Ctx { doc, styles, env, paints: Vec::new(), hits: Vec::new(), seq: 0 };
    let vp = RectU32 { x: 0, y: 0, w: env.viewport_w, h: env.viewport_h };
    let canvas_bg = find_canvas_bg(&ctx);
    let total_h = layout_block(&mut ctx, doc.root, vp, vp, 0, 0);
    let painted_h = ctx.paints.iter().fold(total_h, |acc, (_, _, cmd)| match cmd {
        PaintCmd::FillRect { rect, .. }
        | PaintCmd::StrokeRect { rect, .. }
        | PaintCmd::DrawImage { rect, .. } => {
            acc.max(rect.y.saturating_add(rect.h))
        }
        PaintCmd::TextRun { y, font_size, .. } => acc.max(y.saturating_add(*font_size).saturating_add(8)),
    });
    let full_h = painted_h.max(env.viewport_h);
    let bg_rect = RectU32 { x: 0, y: 0, w: env.viewport_w, h: full_h };
    ctx.paints.push((i32::MIN, 0, PaintCmd::FillRect { rect: bg_rect, color: canvas_bg, radius: 0 }));
    ctx.paints.sort_by_key(|(z, ord, _)| (*z, *ord));
    ctx.hits.sort_by_key(|(z, ord, _)| (*z, *ord));
    LayoutScene {
        viewport_w: env.viewport_w,
        viewport_h: env.viewport_h,
        content_h: full_h,
        paint_cmds: ctx.paints.into_iter().map(|(_, _, c)| c).collect(),
        hit_regions: ctx.hits.into_iter().map(|(_, _, h)| h).collect(),
    }
}

fn layout_block(ctx: &mut Ctx<'_>, pid: NodeId, area: RectU32, cb: RectU32, z: i32, d: usize) -> u32 {
    if d > 48 { return 0; }
    let children = ctx.doc.node(pid).map(|n| n.children.clone()).unwrap_or_default();
    let (mut cy, mut ix, mut lh) = (area.y, area.x, 0u32);
    for cid in children {
        let cst = ctx.style(cid).clone();
        if cst.display == DisplayV2::None { continue; }
        let (mw, mh) = measure_v2(ctx, cid, area.w, d.saturating_add(1));
        if matches!(cst.position, PositionV2::Absolute | PositionV2::Fixed) {
            let base = if cst.position == PositionV2::Fixed {
                RectU32 { x: 0, y: 0, w: ctx.env.viewport_w, h: ctx.env.viewport_h }
            } else { cb };
            let abs_shrink = cst.width.is_none() && (cst.left.is_none() || cst.right.is_none());
            let (amw, amh) = measure_v2_ex(ctx, cid, base.w.max(area.w), d.saturating_add(1), abs_shrink);
            let ax = if let Some(l) = cst.left {
                add_i32(base.x, l)
            } else if let Some(r) = cst.right {
                add_i32(base.x.saturating_add(base.w).saturating_sub(amw), r.saturating_neg())
            } else { base.x };
            let ay = if let Some(t) = cst.top {
                add_i32(base.y, t)
            } else if let Some(b) = cst.bottom {
                add_i32(base.y.saturating_add(base.h).saturating_sub(amh), b.saturating_neg())
            } else { base.y };
            let slot = RectU32 { x: ax, y: ay, w: amw, h: amh };
            let _ = layout_node(ctx, cid, slot, cb, Some((amw, amh)), (z, d.saturating_add(1)));
            continue;
        }
        if (matches!(cst.display, DisplayV2::Inline | DisplayV2::InlineBlock) || cst.inline_flex)
            && ctx.doc.element(cid).is_some()
        {
            if ix > area.x && ix.saturating_add(mw) > area.x.saturating_add(area.w) {
                cy = cy.saturating_add(lh); ix = area.x; lh = 0;
            }
            let slot = RectU32 { x: ix, y: cy, w: mw, h: mh };
            let h = layout_node(ctx, cid, slot, cb, Some((mw, mh)), (z, d.saturating_add(1)));
            ix = ix.saturating_add(mw);
            lh = lh.max(h);
        } else {
            if lh > 0 { cy = cy.saturating_add(lh); ix = area.x; lh = 0; }
            let slot = RectU32 { x: area.x, y: cy, w: area.w, h: area.h };
            let h = layout_node(ctx, cid, slot, cb, None, (z, d.saturating_add(1)));
            cy = cy.saturating_add(h);
        }
    }
    cy.saturating_add(lh).saturating_sub(area.y)
}

pub(crate) fn layout_node(
    ctx: &mut Ctx<'_>,
    id: NodeId,
    area: RectU32,
    cb: RectU32,
    forced: Option<(u32, u32)>,
    zd: (i32, usize),
) -> u32 {
    if zd.1 > 48 { return 0; }
    let Some(node) = ctx.doc.node(id) else { return 0 };
    let st = ctx.style(id).clone();
    match &node.kind {
        NodeKind::Document => 0,
        NodeKind::Text(t) => {
            let lines = wrap_text_lines_styled(t, st.font_size, st.font_bold, area.w, st.preserve_newlines, st.nowrap);
            let lead = st.line_height.saturating_sub(st.font_size) / 2;
            let mut ty = area.y;
            for line in &lines {
                let lw = text_width_px(line, st.font_size, st.font_bold);
                let tx = match st.text_align {
                    TextAlign::Center => area.x.saturating_add(area.w.saturating_sub(lw) / 2),
                    TextAlign::Right => area.x.saturating_add(area.w.saturating_sub(lw)),
                    TextAlign::Left => area.x,
                };
                ctx.push_paint(zd.0, PaintCmd::TextRun {
                    x: tx, y: ty.saturating_add(lead), text: line.clone(),
                    color: st.color, font_size: st.font_size, bold: st.font_bold,
                });
                ty = ty.saturating_add(st.line_height);
            }
            ty.saturating_sub(area.y)
        }
        NodeKind::Element(el) => {
            if st.display == DisplayV2::None { return 0; }
            let (bw, bh) = forced.unwrap_or_else(|| measure_v2(ctx, id, area.w, zd.1));
            let mut bx = if st.margin_auto_x && bw < area.w {
                area.x.saturating_add(area.w.saturating_sub(bw) / 2)
            } else {
                area.x.saturating_add(st.margin[3])
            };
            let mut by = area.y.saturating_add(st.margin[0]);
            if st.position == PositionV2::Relative {
                bx = add_i32(bx, st.left.unwrap_or(0));
                by = add_i32(by, st.top.unwrap_or(0));
            }
            let rect = RectU32 { x: bx, y: by, w: bw, h: bh };
            let z = if st.position != PositionV2::Static || st.z_index != 0 { st.z_index } else { zd.0 };
            let ncb = if st.position != PositionV2::Static { rect } else { cb };
            if st.background.a > 0 {
                ctx.push_paint(z, PaintCmd::FillRect { rect, color: st.background, radius: st.border_radius });
            }
            if let Some(bc) = st.border_color {
                ctx.push_paint(z, PaintCmd::StrokeRect { rect, color: bc, radius: st.border_radius });
            }
            ctx.push_hit(z, HitRegion { node_id: id, x: bx, y: by, w: bw, h: bh, role: el.tag.clone() });
            let inner = RectU32 {
                x: bx.saturating_add(st.padding[3]),
                y: by.saturating_add(st.padding[0]),
                w: bw.saturating_sub(st.padding[1]).saturating_sub(st.padding[3]),
                h: bh.saturating_sub(st.padding[0]).saturating_sub(st.padding[2]),
            };
            let used_inner_h = if el.tag == "img" {
                let src = ctx.doc.get_attr(id, "src").unwrap_or("").to_string();
                let alt = ctx.doc.get_attr(id, "alt").unwrap_or("").to_string();
                if inner.w > 0 && inner.h > 0 && !src.is_empty() {
                    ctx.push_paint(z, PaintCmd::DrawImage {
                        rect: inner, src, alt, radius: st.border_radius,
                    });
                }
                inner.h
            } else if el.tag == "svg" {
                if inner.w > 0 && inner.h > 0 {
                    for cmd in compile_svg_element_with_color(ctx.doc, id, inner, st.color) {
                        ctx.push_paint(z, cmd);
                    }
                }
                inner.h
            } else if matches!(el.tag.as_str(), "input" | "textarea" | "select") {
                let txt = if !el.value.is_empty() { el.value.as_str() }
                    else { ctx.doc.get_attr(id, "placeholder").unwrap_or("") };
                if !txt.is_empty() {
                    ctx.push_paint(z, PaintCmd::TextRun {
                        x: inner.x, y: inner.y, text: txt.to_string(),
                        color: st.color, font_size: st.font_size, bold: st.font_bold,
                    });
                }
                inner.h
            } else {
                match st.display {
                    DisplayV2::Flex => layout_flex(ctx, id, &st, inner, ncb, (z, zd.1)),
                    DisplayV2::Grid => layout_grid(ctx, id, &st, inner, ncb, (z, zd.1)),
                    DisplayV2::Table => layout_table(ctx, id, inner, ncb, (z, zd.1)),
                    _ => layout_block(ctx, id, inner, ncb, z, zd.1),
                }
            };
            let actual_bh = if st.height.is_some() {
                bh
            } else {
                bh.max(used_inner_h.saturating_add(st.padding[0]).saturating_add(st.padding[2]))
            };
            actual_bh.saturating_add(st.margin[0]).saturating_add(st.margin[2])
        }
    }
}

fn add_i32(base: u32, d: i32) -> u32 {
    if d >= 0 { base.saturating_add(d as u32) } else { base.saturating_sub(d.unsigned_abs()) }
}
