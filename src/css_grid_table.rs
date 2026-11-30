//! Multi-mode V2 layout engine: Word-Wrap Inline, Block, Flexbox, CSS Grid, Table, SVG, z-index.

#[path = "css_stack.rs"]
pub(crate) mod css_stack;
#[cfg(test)]
#[path = "css_k3_tests.rs"]
mod css_k3_tests;

pub use crate::css_measure::{
    char_advance_v2, compute_box_styles, resolve_grid_tracks, wrap_text_lines, wrap_text_lines_pre,
};

use crate::css_cascade::{
    AlignV2, DisplayV2, FlexDirV2, JustifyV2, MediaEnv, PositionV2, StyleV2, TextAlign,
};
use crate::css_flex_table::{layout_flex, layout_grid, layout_table};
use crate::css_grid_table::css_stack::{
    add_i32_u32, apply_transform_offset, clip_hit_region, clip_paint_cmd,
    establishes_stacking_context, resolve_sticky_pos, FrameCtx, StackPath,
};
use crate::css_layout::{rect_intersect, ColorRgba, HitRegion, LayoutScene, PaintCmd, RectU32};
use crate::css_measure::{measure_v2, measure_v2_ex, text_width_px, wrap_text_lines_styled};
use crate::css_text::truncate_text_ellipsis;
use crate::html_dom::{composed_children, Document, NodeId, NodeKind};
use crate::svg_canvas::compile_svg_element_with_color;

pub(crate) struct Ctx<'a> {
    pub(crate) doc: &'a Document,
    pub(crate) styles: Vec<StyleV2>,
    pub(crate) env: &'a MediaEnv,
    paints: Vec<(StackPath, usize, PaintCmd)>,
    hits: Vec<(StackPath, usize, HitRegion)>,
    clips: Vec<(NodeId, RectU32)>,
    seq: usize,
    next_sc_id: usize,
}

impl Ctx<'_> {
    pub(crate) fn style(&self, id: NodeId) -> &StyleV2 {
        self.styles.get(id).or_else(|| self.styles.first()).unwrap_or(&DEFAULT_STYLE)
    }

    pub(crate) fn alloc_sc_id(&mut self) -> usize {
        self.next_sc_id = self.next_sc_id.saturating_add(1);
        self.next_sc_id
    }

    pub(crate) fn push_paint(
        &mut self,
        path: &StackPath,
        clip: Option<RectU32>,
        ellipsis: bool,
        cmd: PaintCmd,
    ) {
        let final_cmd = match clip {
            Some(cr) => match clip_paint_cmd(cmd, cr, ellipsis) {
                Some(c) => c,
                None => return,
            },
            None => cmd,
        };
        self.paints.push((path.clone(), self.seq, final_cmd));
        self.seq = self.seq.saturating_add(1);
    }

    pub(crate) fn push_hit(&mut self, path: &StackPath, clip: Option<RectU32>, hit: HitRegion) {
        let final_hit = match clip {
            Some(cr) => match clip_hit_region(hit, cr) {
                Some(h) => h,
                None => return,
            },
            None => hit,
        };
        self.hits.push((path.clone(), self.seq, final_hit));
        self.seq = self.seq.saturating_add(1);
    }

    pub(crate) fn push_clip(&mut self, id: NodeId, rect: RectU32) {
        self.clips.push((id, rect));
    }
}

static DEFAULT_STYLE: StyleV2 = StyleV2 {
    display: DisplayV2::Block, inline_flex: false, position: PositionV2::Static, top: None,
    left: None, right: None, bottom: None, z_index: 0, z_index_auto: true,
    flex_dir: FlexDirV2::Row, flex_wrap: false, flex_grow: 0, flex_shrink: 1, flex_basis: None,
    justify: JustifyV2::Start, align: AlignV2::Stretch, row_gap: 0, col_gap: 0,
    grid_cols: Vec::new(), grid_col_span: 1, margin: [0; 4], margin_auto_x: false,
    margin_left_auto: false, margin_right_auto: false, padding: [0; 4], width: None,
    fit_content: false, height: None, max_width: None, min_width: None, min_height: None,
    aspect_ratio: None, overflow_hidden: false, text_ellipsis: false, transform_tx: 0,
    transform_ty: 0, transform_tx_pct: 0, transform_ty_pct: 0, has_transform: false,
    background: ColorRgba::TRANSPARENT, bg_clip_text: false, color: ColorRgba::BLACK,
    border_color: None, border_radius: 0, font_size: 16, line_height: 22, line_height_mult: None,
    font_bold: false, text_align: TextAlign::Left, preserve_newlines: false, nowrap: false,
    custom_vars: std::collections::BTreeMap::new(),
};

fn find_canvas_bg(ctx: &Ctx<'_>) -> ColorRgba {
    for want in ["body", "html"] {
        for n in &ctx.doc.nodes {
            if let NodeKind::Element(el) = &n.kind {
                if el.tag == want && !ctx.doc.is_in_inert_template(n.id) {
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
    let mut ctx = Ctx {
        doc,
        styles,
        env,
        paints: Vec::new(),
        hits: Vec::new(),
        clips: Vec::new(),
        seq: 0,
        next_sc_id: 0,
    };
    let vp = RectU32 { x: 0, y: 0, w: env.viewport_w, h: env.viewport_h };
    let canvas_bg = find_canvas_bg(&ctx);
    let root_frame = FrameCtx::root();
    let total_h = layout_block(&mut ctx, doc.root, vp, vp, &root_frame);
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
    ctx.paints.push((
        vec![(i32::MIN, 0)],
        0,
        PaintCmd::FillRect { rect: bg_rect, color: canvas_bg, radius: 0 },
    ));
    ctx.paints.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
    ctx.hits.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
    LayoutScene {
        viewport_w: env.viewport_w,
        viewport_h: env.viewport_h,
        content_h: full_h,
        paint_cmds: ctx.paints.into_iter().map(|(_, _, c)| c).collect(),
        hit_regions: ctx.hits.into_iter().map(|(_, _, h)| h).collect(),
        clip_bounds: ctx.clips,
    }
}

pub(crate) fn layout_out_of_flow(
    ctx: &mut Ctx<'_>,
    cid: NodeId,
    area: RectU32,
    cb: RectU32,
    frame: &FrameCtx,
) {
    let cst = ctx.style(cid).clone();
    let base = if cst.position == PositionV2::Fixed {
        RectU32 { x: 0, y: ctx.env.scroll_y, w: ctx.env.viewport_w, h: ctx.env.viewport_h }
    } else {
        cb
    };
    let next_depth = frame.depth.saturating_add(1);
    let (mut amw, mut amh) = if cst.width.is_none() {
        if let (Some(l), Some(r)) = (cst.left, cst.right) {
            let mut lr_w = base
                .w
                .saturating_sub(l.max(0) as u32)
                .saturating_sub(r.max(0) as u32);
            if let Some(mx) = cst.max_width { lr_w = lr_w.min(mx); }
            if let Some(mn) = cst.min_width { lr_w = lr_w.max(mn); }
            let (_, mh) = measure_v2_ex(ctx, cid, lr_w, next_depth, false);
            (lr_w, mh)
        } else {
            measure_v2_ex(ctx, cid, base.w.max(area.w), next_depth, true)
        }
    } else {
        measure_v2_ex(ctx, cid, base.w.max(area.w), next_depth, false)
    };
    if cst.height.is_none() {
        if let (Some(t), Some(b)) = (cst.top, cst.bottom) {
            if base.h > 0 {
                let tb_h = base
                    .h
                    .saturating_sub(t.max(0) as u32)
                    .saturating_sub(b.max(0) as u32);
                amh = tb_h.max(cst.min_height.unwrap_or(0));
            }
        }
    }
    if let Some(ew) = cst.width {
        amw = ew;
    }
    let ax = if let Some(l) = cst.left {
        add_i32_u32(base.x, l)
    } else if let Some(r) = cst.right {
        add_i32_u32(base.x.saturating_add(base.w).saturating_sub(amw), r.saturating_neg())
    } else {
        base.x
    };
    let ay = if let Some(t) = cst.top {
        add_i32_u32(base.y, t)
    } else if let Some(b) = cst.bottom {
        add_i32_u32(base.y.saturating_add(base.h).saturating_sub(amh), b.saturating_neg())
    } else {
        base.y
    };
    let mut oof_frame = frame.next_depth();
    if cst.position == PositionV2::Fixed {
        oof_frame.clip = None;
        oof_frame.ellipsis = false;
    }
    let slot = RectU32 { x: ax, y: ay, w: amw, h: amh };
    let _ = layout_node(ctx, cid, slot, base, Some((amw, amh)), &oof_frame);
}

fn layout_block(ctx: &mut Ctx<'_>, pid: NodeId, area: RectU32, cb: RectU32, frame: &FrameCtx) -> u32 {
    if frame.depth > 48 { return 0; }
    let children = composed_children(ctx.doc, pid);
    let child_frame = frame.next_depth();
    let (mut cy, mut ix, mut lh) = (area.y, area.x, 0u32);
    for cid in children {
        let (display, position, inline_flex) = {
            let cst = ctx.style(cid);
            (cst.display, cst.position, cst.inline_flex)
        };
        if display == DisplayV2::None { continue; }
        if matches!(position, PositionV2::Absolute | PositionV2::Fixed) {
            layout_out_of_flow(ctx, cid, area, cb, frame);
            continue;
        }
        let (mw, mh) = measure_v2(ctx, cid, area.w, child_frame.depth);
        if (matches!(display, DisplayV2::Inline | DisplayV2::InlineBlock) || inline_flex)
            && ctx.doc.element(cid).is_some()
        {
            if ix > area.x && ix.saturating_add(mw) > area.x.saturating_add(area.w) {
                cy = cy.saturating_add(lh); ix = area.x; lh = 0;
            }
            let slot = RectU32 { x: ix, y: cy, w: mw, h: mh };
            let h = layout_node(ctx, cid, slot, cb, Some((mw, mh)), &child_frame);
            ix = ix.saturating_add(mw);
            lh = lh.max(h);
        } else {
            if lh > 0 { cy = cy.saturating_add(lh); ix = area.x; lh = 0; }
            let slot = RectU32 { x: area.x, y: cy, w: area.w, h: area.h };
            let h = layout_node(ctx, cid, slot, cb, None, &child_frame);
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
    frame: &FrameCtx,
) -> u32 {
    if frame.depth > 48 { return 0; }
    let Some(node) = ctx.doc.node(id) else { return 0 };
    let st = ctx.style(id).clone();
    match &node.kind {
        NodeKind::Document | NodeKind::Comment(_) => 0,
        NodeKind::Text(t) => {
            let mut paint_path = frame.stack.clone();
            paint_path.push((0, 0));
            let use_ellipsis = st.nowrap
                && (st.overflow_hidden || frame.clip.is_some())
                && (st.text_ellipsis || frame.ellipsis);
            let lines = wrap_text_lines_styled(t, st.font_size, st.font_bold, area.w, st.preserve_newlines, st.nowrap);
            let lead = st.line_height.saturating_sub(st.font_size) / 2;
            let mut ty = area.y;
            for line in lines {
                let text = if use_ellipsis && text_width_px(&line, st.font_size, st.font_bold) > area.w {
                    truncate_text_ellipsis(&line, st.font_size, st.font_bold, area.w)
                } else {
                    line
                };
                let lw = text_width_px(&text, st.font_size, st.font_bold);
                let tx = match st.text_align {
                    TextAlign::Center => area.x.saturating_add(area.w.saturating_sub(lw) / 2),
                    TextAlign::Right => area.x.saturating_add(area.w.saturating_sub(lw)),
                    TextAlign::Left => area.x,
                };
                ctx.push_paint(&paint_path, frame.clip, use_ellipsis, PaintCmd::TextRun {
                    x: tx, y: ty.saturating_add(lead), text,
                    color: st.color, font_size: st.font_size, bold: st.font_bold,
                });
                ty = ty.saturating_add(st.line_height);
            }
            ty.saturating_sub(area.y)
        }
        NodeKind::Element(el) => {
            if st.display == DisplayV2::None { return 0; }
            let (bw, bh) = forced.unwrap_or_else(|| measure_v2(ctx, id, area.w, frame.depth));
            let mut bx = if st.margin_auto_x && bw < area.w {
                area.x.saturating_add(area.w.saturating_sub(bw) / 2)
            } else {
                area.x.saturating_add(st.margin[3])
            };
            let mut by = area.y.saturating_add(st.margin[0]);
            if st.position == PositionV2::Relative {
                bx = add_i32_u32(bx, st.left.unwrap_or(0));
                by = add_i32_u32(by, st.top.unwrap_or(0));
            } else if st.position == PositionV2::Sticky {
                let sticky_bounds = frame.flow_cb.unwrap_or(cb);
                let (sx, sy) = resolve_sticky_pos(bx, by, bw, bh, sticky_bounds, &st, ctx.env.scroll_y);
                bx = sx;
                by = sy;
            }
            if st.has_transform {
                let (tx, ty) = apply_transform_offset(bx, by, bw, bh, &st);
                bx = tx;
                by = ty;
            }
            let rect = RectU32 { x: bx, y: by, w: bw, h: bh };
            let (own_path, child_stack) = if establishes_stacking_context(&st) {
                let sc_id = ctx.alloc_sc_id();
                let zi = if st.z_index_auto { 0 } else { st.z_index };
                let mut sc_path = frame.stack.clone();
                sc_path.push((zi, sc_id));
                (sc_path.clone(), sc_path)
            } else {
                let mut norm_path = frame.stack.clone();
                norm_path.push((0, 0));
                (norm_path, frame.stack.clone())
            };
            let ncb = if st.position != PositionV2::Static || st.has_transform { rect } else { cb };
            if st.background.a > 0 {
                ctx.push_paint(
                    &own_path,
                    frame.clip,
                    frame.ellipsis,
                    PaintCmd::FillRect { rect, color: st.background, radius: st.border_radius },
                );
            }
            if let Some(bc) = st.border_color {
                ctx.push_paint(
                    &own_path,
                    frame.clip,
                    frame.ellipsis,
                    PaintCmd::StrokeRect { rect, color: bc, radius: st.border_radius },
                );
            }
            ctx.push_hit(
                &own_path,
                frame.clip,
                HitRegion { node_id: id, x: bx, y: by, w: bw, h: bh, role: el.tag.clone() },
            );
            let inner = RectU32 {
                x: bx.saturating_add(st.padding[3]),
                y: by.saturating_add(st.padding[0]),
                w: bw.saturating_sub(st.padding[1]).saturating_sub(st.padding[3]),
                h: bh.saturating_sub(st.padding[0]).saturating_sub(st.padding[2]),
            };
            let hard_clip = st.overflow_hidden
                && !matches!(el.tag.as_str(), "html" | "body")
                && st.height.is_some()
                && rect.w > 0
                && rect.h > 0
                && rect.h < ctx.env.viewport_h;
            let child_clip = if hard_clip {
                let clipped = match frame.clip {
                    Some(pc) => rect_intersect(rect, pc),
                    None => Some(rect),
                };
                let eff = clipped.unwrap_or(RectU32 { x: rect.x, y: rect.y, w: 0, h: 0 });
                ctx.push_clip(id, eff);
                Some(eff)
            } else {
                frame.clip
            };
            let child_ellipsis = st.text_ellipsis || frame.ellipsis;
            let next_flow_cb = if inner.h > 0 { Some(inner) } else { frame.flow_cb };
            let child_frame = FrameCtx {
                stack: child_stack,
                clip: child_clip,
                flow_cb: next_flow_cb,
                ellipsis: child_ellipsis,
                depth: frame.depth,
            };
            let used_inner_h = if el.tag == "img" {
                let src = ctx.doc.get_attr(id, "src").unwrap_or("").to_string();
                let alt = ctx.doc.get_attr(id, "alt").unwrap_or("").to_string();
                if inner.w > 0 && inner.h > 0 && !src.is_empty() {
                    ctx.push_paint(&own_path, child_clip, child_ellipsis, PaintCmd::DrawImage {
                        rect: inner, src, alt, radius: st.border_radius,
                    });
                }
                inner.h
            } else if el.tag == "svg" {
                if inner.w > 0 && inner.h > 0 {
                    for cmd in compile_svg_element_with_color(ctx.doc, id, inner, st.color) {
                        ctx.push_paint(&own_path, child_clip, child_ellipsis, cmd);
                    }
                }
                inner.h
            } else if matches!(el.tag.as_str(), "input" | "textarea" | "select") {
                let txt = if !el.value.is_empty() { el.value.as_str() }
                    else { ctx.doc.get_attr(id, "placeholder").unwrap_or("") };
                if !txt.is_empty() {
                    ctx.push_paint(&own_path, child_clip, child_ellipsis, PaintCmd::TextRun {
                        x: inner.x, y: inner.y, text: txt.to_string(),
                        color: st.color, font_size: st.font_size, bold: st.font_bold,
                    });
                }
                inner.h
            } else {
                match st.display {
                    DisplayV2::Flex => layout_flex(ctx, id, &st, inner, ncb, &child_frame),
                    DisplayV2::Grid => layout_grid(ctx, id, &st, inner, ncb, &child_frame),
                    DisplayV2::Table => layout_table(ctx, id, inner, ncb, &child_frame),
                    _ => layout_block(ctx, id, inner, ncb, &child_frame),
                }
            };
            let actual_bh = if st.height.is_some() || hard_clip || st.aspect_ratio.is_some() {
                bh
            } else {
                bh.max(used_inner_h.saturating_add(st.padding[0]).saturating_add(st.padding[2]))
            };
            actual_bh.saturating_add(st.margin[0]).saturating_add(st.margin[2])
        }
    }
}
