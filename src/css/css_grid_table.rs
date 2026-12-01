//! Multi-mode V2 layout engine: Word-Wrap Inline, Block, Flexbox, CSS Grid, Table, SVG, z-index.

pub(crate) use super::css_stack;

pub use crate::css_measure::{
    char_advance_v2, compute_box_styles, compute_box_styles_with_rules, resolve_grid_tracks,
    wrap_text_lines, wrap_text_lines_pre,
};

use std::sync::OnceLock;

use crate::css_cascade::{
    CssRuleV2, DisplayV2, MediaEnv, PositionV2, RuleIndex, StyleV2, TextAlign,
};
use crate::css_flex_table::{layout_flex, layout_grid, layout_table};
use crate::css_grid_table::css_stack::{
    apply_opacity_to_cmd, clip_hit_region, clip_paint_cmd, clip_signed_rect_to_u32,
    compute_transform_delta, establishes_stacking_context, is_offscreen_neg, resolve_sticky_pos,
    scale_color_opacity, split_signed_u32, FrameCtx, StackPath,
};
use crate::css_layout::{rect_intersect, ColorRgba, HitRegion, LayoutScene, PaintCmd, RectU32};
use crate::css_measure::{
    compute_box_styles_with_rules as build_styles_with_rules, measure_v2, measure_v2_ex,
    parse_doc_rules_and_index,
};
use crate::css_text::{text_width_px_styled, truncate_text_ellipsis, wrap_text_lines_v2};
use crate::html_dom::{composed_children, Document, NodeId, NodeKind};
use crate::svg_canvas::compile_svg_element_with_color;

pub(crate) struct Ctx<'a> {
    pub(crate) doc: &'a Document,
    pub(crate) styles: Vec<StyleV2>,
    pub(crate) env: &'a MediaEnv,
    paints: Vec<(StackPath, usize, (NodeId, PaintCmd))>,
    hits: Vec<(StackPath, usize, HitRegion)>,
    clips: Vec<(NodeId, RectU32)>,
    seq: usize,
    next_sc_id: usize,
}

impl Ctx<'_> {
    pub(crate) fn style(&self, id: NodeId) -> &StyleV2 {
        static DEFAULT_STYLE: OnceLock<StyleV2> = OnceLock::new();
        self.styles
            .get(id)
            .or_else(|| self.styles.first())
            .unwrap_or_else(|| DEFAULT_STYLE.get_or_init(StyleV2::default))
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
        self.push_paint_for(usize::MAX, path, clip, ellipsis, cmd);
    }

    pub(crate) fn push_paint_for(
        &mut self,
        node_id: NodeId,
        path: &StackPath,
        clip: Option<RectU32>,
        ellipsis: bool,
        cmd: PaintCmd,
    ) {
        push_clipped(&mut self.paints, &mut self.seq, path, clip, (node_id, cmd), |(nid, c), cr| {
            clip_paint_cmd(c, cr, ellipsis).map(|cc| (nid, cc))
        });
    }

    pub(crate) fn push_paint_opacity(
        &mut self,
        node_id: NodeId,
        path: &StackPath,
        clip: Option<RectU32>,
        ellipsis: bool,
        eff_opacity: f32,
        cmd: PaintCmd,
    ) {
        if let Some(scaled) = apply_opacity_to_cmd(cmd, eff_opacity) {
            self.push_paint_for(node_id, path, clip, ellipsis, scaled);
        }
    }

    pub(crate) fn push_hit(&mut self, path: &StackPath, clip: Option<RectU32>, hit: HitRegion) {
        push_clipped(&mut self.hits, &mut self.seq, path, clip, hit, clip_hit_region);
    }

    pub(crate) fn push_clip(&mut self, id: NodeId, rect: RectU32) {
        self.clips.push((id, rect));
    }
}

fn push_clipped<T>(
    out: &mut Vec<(StackPath, usize, T)>,
    seq: &mut usize,
    path: &StackPath,
    clip: Option<RectU32>,
    item: T,
    f: impl FnOnce(T, RectU32) -> Option<T>,
) {
    let final_item = match clip {
        Some(cr) => match f(item, cr) {
            Some(c) => c,
            None => return,
        },
        None => item,
    };
    out.push((path.clone(), *seq, final_item));
    *seq = seq.saturating_add(1);
}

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
    let (rules, index) = parse_doc_rules_and_index(doc, stylesheet, env);
    let (scene, _, _) = layout_document_v2_with_rules(doc, &rules, Some(&index), env);
    scene
}

pub fn layout_document_v2_with_rules(
    doc: &Document,
    rules: &[CssRuleV2],
    index: Option<&RuleIndex>,
    env: &MediaEnv,
) -> (LayoutScene, Vec<StyleV2>, Vec<Vec<usize>>) {
    let styles = build_styles_with_rules(doc, rules, index, env);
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
    let painted_h = ctx.paints.iter().fold(total_h, |acc, (_, _, (_, cmd))| match cmd {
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
        (usize::MAX, PaintCmd::FillRect { rect: bg_rect, color: canvas_bg, radius: 0 }),
    ));
    ctx.paints.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
    ctx.hits.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
    let node_count = doc.nodes.len();
    let mut node_to_paint_cmd = vec![Vec::new(); node_count];
    let mut paint_cmds = Vec::with_capacity(ctx.paints.len());
    for (cmd_idx, (_, _, (nid, cmd))) in ctx.paints.into_iter().enumerate() {
        if nid < node_count {
            if let Some(slot) = node_to_paint_cmd.get_mut(nid) {
                slot.push(cmd_idx);
            }
            if matches!(cmd, PaintCmd::TextRun { .. }) {
                if let Some(pid) = doc.node(nid).and_then(|n| n.parent) {
                    if doc.element(pid).is_some() {
                        if let Some(pslot) = node_to_paint_cmd.get_mut(pid) {
                            pslot.push(cmd_idx);
                        }
                    }
                }
            }
        }
        paint_cmds.push(cmd);
    }
    let scene = LayoutScene {
        viewport_w: env.viewport_w,
        viewport_h: env.viewport_h,
        content_h: full_h,
        paint_cmds,
        hit_regions: ctx.hits.into_iter().map(|(_, _, h)| h).collect(),
        clip_bounds: ctx.clips,
    };
    (scene, ctx.styles, node_to_paint_cmd)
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
        frame.fixed_cb.unwrap_or(RectU32 {
            x: 0,
            y: ctx.env.scroll_y,
            w: ctx.env.viewport_w,
            h: ctx.env.viewport_h,
        })
    } else {
        cb
    };
    let next_depth = frame.depth.saturating_add(1);
    let (mut amw, mut amh) = if cst.width.is_none() {
        if let (Some(l), Some(r)) = (cst.left, cst.right) {
            let lr_i = (base.w as i32).saturating_sub(l).saturating_sub(r);
            let mut lr_w = if lr_i <= 0 { 0 } else { lr_i as u32 };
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
                let tb_i = (base.h as i32).saturating_sub(t).saturating_sub(b);
                let tb_h = if tb_i <= 0 { 0 } else { tb_i as u32 };
                amh = tb_h.max(cst.min_height.unwrap_or(0));
            }
        }
    }
    if let Some(ew) = cst.width {
        amw = ew;
    }
    let ax_i = if let Some(l) = cst.left {
        (base.x as i32).saturating_add(l)
    } else if let Some(r) = cst.right {
        (base.x.saturating_add(base.w).saturating_sub(amw) as i32).saturating_sub(r)
    } else {
        base.x as i32
    };
    let ay_i = if let Some(t) = cst.top {
        (base.y as i32).saturating_add(t)
    } else if let Some(b) = cst.bottom {
        (base.y.saturating_add(base.h).saturating_sub(amh) as i32).saturating_sub(b)
    } else {
        base.y as i32
    };
    let mut oof_frame = frame.next_depth();
    if cst.position == PositionV2::Fixed {
        if frame.fixed_cb.is_none() {
            oof_frame.clip = None;
            oof_frame.ellipsis = false;
        }
        oof_frame.tx = frame.fixed_tx;
        oof_frame.ty = frame.fixed_ty;
    }
    let ax = if ax_i < 0 {
        oof_frame.tx = oof_frame.tx.saturating_add(ax_i);
        0
    } else {
        ax_i as u32
    };
    let ay = if ay_i < 0 {
        oof_frame.ty = oof_frame.ty.saturating_add(ay_i);
        0
    } else {
        ay_i as u32
    };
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

fn emit_text_node(
    ctx: &mut Ctx<'_>,
    id: NodeId,
    t: &str,
    area: RectU32,
    st: &StyleV2,
    frame: &FrameCtx,
) -> u32 {
    let mut paint_path = frame.stack.clone();
    paint_path.push((0, 0));
    let use_ellipsis = st.nowrap
        && (st.overflow_hidden || frame.clip.is_some())
        && (st.text_ellipsis || frame.ellipsis);
    let lines = wrap_text_lines_v2(
        t, st.font_size, st.font_bold, area.w, st.preserve_newlines, st.nowrap, st.font_mono,
    );
    let lead = st.line_height.saturating_sub(st.font_size) / 2;
    let can_paint = !st.visibility_hidden && frame.eff_opacity > 0.001;
    let text_color = if can_paint {
        scale_color_opacity(st.color, frame.eff_opacity)
    } else {
        None
    };
    let mut ty = area.y;
    for line in lines {
        if let Some(col) = text_color {
            let text = if use_ellipsis
                && text_width_px_styled(&line, st.font_size, st.font_bold, st.font_mono) > area.w
            {
                truncate_text_ellipsis(&line, st.font_size, st.font_bold, area.w)
            } else {
                line
            };
            let lw = text_width_px_styled(&text, st.font_size, st.font_bold, st.font_mono);
            let tx = match st.text_align {
                TextAlign::Center => area.x.saturating_add(area.w.saturating_sub(lw) / 2),
                TextAlign::Right => area.x.saturating_add(area.w.saturating_sub(lw)),
                TextAlign::Left => area.x,
            };
            let sx_i = (tx as i32).saturating_add(frame.tx);
            let sy_i = (ty.saturating_add(lead) as i32).saturating_add(frame.ty);
            if !is_offscreen_neg(sx_i, sy_i, lw, st.font_size) {
                let px = if sx_i < 0 { 0 } else { sx_i as u32 };
                let py = if sy_i < 0 { 0 } else { sy_i as u32 };
                ctx.push_paint_for(id, &paint_path, frame.clip, use_ellipsis, PaintCmd::TextRun {
                    x: px, y: py, text, color: col, font_size: st.font_size, bold: st.font_bold,
                });
            }
        }
        ty = ty.saturating_add(st.line_height);
    }
    ty.saturating_sub(area.y)
}

fn emit_element_self_paint(
    ctx: &mut Ctx<'_>,
    id: NodeId,
    own_path: &StackPath,
    screen_rect: Option<RectU32>,
    st: &StyleV2,
    frame: &FrameCtx,
    node_opacity: f32,
) {
    let Some(sr) = screen_rect else { return };
    if st.visibility_hidden || node_opacity <= 0.001 {
        return;
    }
    if let Some(bg) = scale_color_opacity(st.background, node_opacity) {
        ctx.push_paint_for(
            id,
            own_path,
            frame.clip,
            frame.ellipsis,
            PaintCmd::FillRect { rect: sr, color: bg, radius: st.border_radius },
        );
    }
    if let Some(bc) = st.border_color.and_then(|c| scale_color_opacity(c, node_opacity)) {
        ctx.push_paint_for(
            id,
            own_path,
            frame.clip,
            frame.ellipsis,
            PaintCmd::StrokeRect { rect: sr, color: bc, radius: st.border_radius },
        );
    }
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
        NodeKind::Text(t) => emit_text_node(ctx, id, t, area, &st, frame),
        NodeKind::Element(el) => {
            if st.display == DisplayV2::None { return 0; }
            let (bw, bh) = forced.unwrap_or_else(|| measure_v2(ctx, id, area.w, frame.depth));
            let mut bx = if st.margin_auto_x && bw < area.w {
                area.x.saturating_add(area.w.saturating_sub(bw) / 2)
            } else {
                area.x.saturating_add(st.margin[3])
            };
            let mut by = area.y.saturating_add(st.margin[0]);
            let (mut rel_dx, mut rel_dy) = (0i32, 0i32);
            if st.position == PositionV2::Relative {
                let (nx, rdx) = split_signed_u32(bx, st.left.unwrap_or(0));
                let (ny, rdy) = split_signed_u32(by, st.top.unwrap_or(0));
                bx = nx;
                by = ny;
                rel_dx = rdx;
                rel_dy = rdy;
            } else if st.position == PositionV2::Sticky {
                let sticky_bounds = frame.flow_cb.unwrap_or(cb);
                let (sx, sy) = resolve_sticky_pos(
                    bx, by, bw, bh, sticky_bounds, &st, ctx.env.scroll_y,
                );
                bx = sx;
                by = sy;
            }
            let (own_dx, own_dy) = compute_transform_delta(bw, bh, &st);
            let total_tx = frame.tx.saturating_add(own_dx).saturating_add(rel_dx);
            let total_ty = frame.ty.saturating_add(own_dy).saturating_add(rel_dy);
            let screen_x_i = (bx as i32).saturating_add(total_tx);
            let screen_y_i = (by as i32).saturating_add(total_ty);
            if bw > 0 && bh > 0 && is_offscreen_neg(screen_x_i, screen_y_i, bw, bh) {
                return bh.saturating_add(st.margin[0]).saturating_add(st.margin[2]);
            }
            let node_opacity = frame.eff_opacity * st.opacity;
            let layout_rect = RectU32 { x: bx, y: by, w: bw, h: bh };
            let screen_rect = clip_signed_rect_to_u32(screen_x_i, screen_y_i, bw, bh);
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
            let ncb = if st.position != PositionV2::Static || st.has_transform {
                layout_rect
            } else {
                cb
            };
            emit_element_self_paint(ctx, id, &own_path, screen_rect, &st, frame, node_opacity);
            if let Some(sr) = screen_rect {
                ctx.push_hit(
                    &own_path,
                    frame.clip,
                    HitRegion {
                        node_id: id, x: sr.x, y: sr.y, w: sr.w, h: sr.h, role: el.tag.clone(),
                    },
                );
            }
            let inner = RectU32 {
                x: bx.saturating_add(st.padding[3]),
                y: by.saturating_add(st.padding[0]),
                w: bw.saturating_sub(st.padding[1]).saturating_sub(st.padding[3]),
                h: bh.saturating_sub(st.padding[0]).saturating_sub(st.padding[2]),
            };
            let screen_inner = clip_signed_rect_to_u32(
                screen_x_i.saturating_add(st.padding[3] as i32),
                screen_y_i.saturating_add(st.padding[0] as i32),
                inner.w,
                inner.h,
            );
            let hard_clip = st.overflow_hidden
                && !matches!(el.tag.as_str(), "html" | "body")
                && st.height.is_some()
                && bw > 0
                && bh > 0
                && bh < ctx.env.viewport_h;
            let child_clip = if hard_clip {
                let eff = screen_rect
                    .and_then(|sr| match frame.clip {
                        Some(pc) => rect_intersect(sr, pc),
                        None => Some(sr),
                    })
                    .unwrap_or(RectU32 { x: 0, y: 0, w: 0, h: 0 });
                ctx.push_clip(id, eff);
                Some(eff)
            } else {
                frame.clip
            };
            let child_ellipsis = st.text_ellipsis || frame.ellipsis;
            let next_flow_cb = if inner.h > 0 { Some(inner) } else { frame.flow_cb };
            let (fixed_cb, fixed_tx, fixed_ty) = if st.has_transform {
                (Some(layout_rect), total_tx, total_ty)
            } else {
                (frame.fixed_cb, frame.fixed_tx, frame.fixed_ty)
            };
            let child_frame = FrameCtx {
                stack: child_stack,
                clip: child_clip,
                flow_cb: next_flow_cb,
                ellipsis: child_ellipsis,
                depth: frame.depth,
                eff_opacity: node_opacity,
                tx: total_tx,
                ty: total_ty,
                fixed_cb,
                fixed_tx,
                fixed_ty,
            };
            let can_paint = !st.visibility_hidden && node_opacity > 0.001;
            let used_inner_h = if el.tag == "img" {
                let src = ctx.doc.get_attr(id, "src").unwrap_or("").to_string();
                let alt = ctx.doc.get_attr(id, "alt").unwrap_or("").to_string();
                if can_paint && !src.is_empty() {
                    if let Some(ir) = screen_inner.filter(|r| r.w > 0 && r.h > 0) {
                        ctx.push_paint_opacity(
                            id,
                            &own_path,
                            child_clip,
                            child_ellipsis,
                            node_opacity,
                            PaintCmd::DrawImage {
                                rect: ir,
                                src,
                                alt,
                                radius: st.border_radius,
                                alpha: 255,
                            },
                        );
                    }
                }
                inner.h
            } else if el.tag == "svg" {
                if can_paint {
                    if let Some(ir) = screen_inner.filter(|r| r.w > 0 && r.h > 0) {
                        for cmd in compile_svg_element_with_color(ctx.doc, id, ir, st.color) {
                            ctx.push_paint_opacity(
                                id, &own_path, child_clip, child_ellipsis, node_opacity, cmd,
                            );
                        }
                    }
                }
                inner.h
            } else if matches!(el.tag.as_str(), "input" | "textarea" | "select") {
                let txt = if !el.value.is_empty() { el.value.as_str() }
                    else { ctx.doc.get_attr(id, "placeholder").unwrap_or("") };
                if can_paint && !txt.is_empty() {
                    if let Some(ir) = screen_inner {
                        ctx.push_paint_opacity(
                            id,
                            &own_path,
                            child_clip,
                            child_ellipsis,
                            node_opacity,
                            PaintCmd::TextRun {
                                x: ir.x, y: ir.y, text: txt.to_string(),
                                color: st.color, font_size: st.font_size, bold: st.font_bold,
                            },
                        );
                    }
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
