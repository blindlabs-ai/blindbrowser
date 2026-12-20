//! Multi-mode V2 layout engine backed by the W3C recursive constraint solver.

pub(crate) use super::css_stack;

pub use crate::css_measure::{
    char_advance_v2, compute_box_styles, compute_box_styles_with_rules, resolve_grid_tracks,
    wrap_text_lines, wrap_text_lines_pre,
};

use std::sync::OnceLock;

use crate::constants::codec_util::{decode_base64_bounded, decode_percent_bounded};
use crate::css_cascade::{
    BgImageV2, BgSizeV2, CssRuleV2, DisplayV2, MediaEnv, PositionV2, RuleIndex, StyleV2,
    DATA_SVG_PREFIX,
};
use crate::css_grid_table::css_stack::{
    apply_opacity_to_cmd, clip_hit_region, clip_paint_cmd, clip_signed_rect_to_u32,
    compute_transform_delta, establishes_stacking_context, is_offscreen_neg, resolve_sticky_pos,
    scale_color_opacity, FrameCtx, StackPath,
};
use crate::css_layout::{rect_intersect, ColorRgba, HitRegion, LayoutScene, PaintCmd, RectU32};
use crate::css_measure::{
    collect_composed_children, compute_box_styles_with_rules as build_styles_with_rules,
    parse_doc_rules_and_index,
};
use crate::css_text::{text_width_px_styled, truncate_text_ellipsis};
use crate::css::solver::solve_document_layout;
use crate::css::solver::types::NodeLayout;
use crate::html_dom::{Document, NodeId, NodeKind};
use crate::svg_canvas::compile_svg_element_with_color;
use crate::svg_raster::compile_svg_element_styled;

struct SceneCtx<'a> {
    doc: &'a Document,
    styles: Vec<StyleV2>,
    env: &'a MediaEnv,
    layouts: Vec<NodeLayout>,
    origins: Vec<(f32, f32, i32, i32)>,
    paints: Vec<(StackPath, usize, (NodeId, PaintCmd))>,
    hits: Vec<(StackPath, usize, HitRegion)>,
    clips: Vec<(NodeId, RectU32)>,
    seq: usize,
    next_sc_id: usize,
}

impl SceneCtx<'_> {
    fn style(&self, id: NodeId) -> &StyleV2 {
        static DEFAULT_STYLE: OnceLock<StyleV2> = OnceLock::new();
        self.styles
            .get(id)
            .or_else(|| self.styles.first())
            .unwrap_or_else(|| DEFAULT_STYLE.get_or_init(StyleV2::default))
    }

    fn alloc_sc_id(&mut self) -> usize {
        self.next_sc_id = self.next_sc_id.saturating_add(1);
        self.next_sc_id
    }

    fn push_paint_for(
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

    fn push_paint_opacity(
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

    fn push_hit(&mut self, path: &StackPath, clip: Option<RectU32>, hit: HitRegion) {
        push_clipped(&mut self.hits, &mut self.seq, path, clip, hit, clip_hit_region);
    }

    fn push_clip(&mut self, id: NodeId, rect: RectU32) {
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

fn find_canvas_bg(ctx: &SceneCtx<'_>) -> ColorRgba {
    for want in ["body", "html"] {
        for n in &ctx.doc.nodes {
            if let NodeKind::Element(el) = &n.kind {
                if el.tag == want && !ctx.doc.is_in_inert_template(n.id) {
                    let bg = ctx.style(n.id).background;
                    if bg.a > 0 {
                        return bg;
                    }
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
    let layouts = solve_document_layout(doc, &styles, env);
    let root_h = layouts.get(doc.root).map_or(0, |l| l.size.height.round().max(0.0) as u32);
    let n_nodes = doc.nodes.len();
    let mut ctx = SceneCtx {
        doc,
        styles,
        env,
        layouts,
        origins: vec![(0.0, 0.0, 0, 0); n_nodes],
        paints: Vec::new(),
        hits: Vec::new(),
        clips: Vec::new(),
        seq: 0,
        next_sc_id: 0,
    };
    let canvas_bg = find_canvas_bg(&ctx);
    let root_frame = FrameCtx::root();
    emit_node_scene(&mut ctx, doc.root, &root_frame);

    let painted_h = ctx.paints.iter().fold(root_h, |acc, (_, _, (_, cmd))| match cmd {
        PaintCmd::FillRect { rect, .. }
        | PaintCmd::StrokeRect { rect, .. }
        | PaintCmd::DrawImage { rect, .. } => acc.max(rect.y.saturating_add(rect.h)),
        PaintCmd::TextRun { y, font_size, .. } => {
            acc.max(y.saturating_add(*font_size).saturating_add(8))
        }
    });
    let full_h = painted_h.max(env.viewport_h);
    let bg_rect = RectU32 { x: 0, y: 0, w: env.viewport_w, h: full_h };
    ctx.paints.push((
        vec![(i32::MIN, 0)],
        0,
        (usize::MAX, PaintCmd::FillRect { rect: bg_rect, color: canvas_bg, radius: 0 }),
    ));
    crate::util_sort::sort_stable_by(&mut ctx.paints, |a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
    crate::util_sort::sort_stable_by(&mut ctx.hits, |a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));

    let mut node_to_paint_cmd = vec![Vec::new(); n_nodes];
    let mut paint_cmds = Vec::with_capacity(ctx.paints.len());
    for (cmd_idx, (_, _, (nid, cmd))) in ctx.paints.into_iter().enumerate() {
        if nid < n_nodes {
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

fn emit_node_scene(ctx: &mut SceneCtx<'_>, id: NodeId, frame: &FrameCtx) {
    if frame.depth > 64 {
        return;
    }
    let Some(node) = ctx.doc.node(id) else { return };
    match &node.kind {
        NodeKind::Comment(_) => {}
        NodeKind::Document => {
            let nl = ctx.layouts.get(id).cloned().unwrap_or_default();
            if let Some(slot) = ctx.origins.get_mut(id) {
                *slot = (0.0, 0.0, 0, 0);
            }
            let vp = RectU32 {
                x: 0,
                y: 0,
                w: nl.size.width.round().max(0.0) as u32,
                h: nl.size.height.round().max(0.0) as u32,
            };
            let mut next_frame = frame.next_depth();
            next_frame.flow_cb = Some(vp);
            let kids = collect_composed_children(ctx.doc, &ctx.styles, id);
            for cid in kids {
                emit_node_scene(ctx, cid, &next_frame);
            }
        }
        NodeKind::Text(_) => {
            let nl = ctx.layouts.get(id).cloned().unwrap_or_default();
            if !nl.placed || nl.text_runs.is_empty() {
                return;
            }
            let (cb_x, cb_y, cb_tx, cb_ty) =
                ctx.origins.get(nl.cb_node).copied().unwrap_or((0.0, 0.0, 0, 0));
            let bx_f = cb_x + nl.location.x;
            let by_f = cb_y + nl.location.y;
            let mut paint_path = frame.stack.clone();
            paint_path.push((0, 0));
            let st = ctx.style(id).clone();
            emit_solved_text_runs(
                ctx,
                &nl.text_runs,
                &paint_path,
                (bx_f, by_f, cb_tx, cb_ty),
                frame,
                &st,
            );
        }
        NodeKind::Element(el) => {
            let st = ctx.style(id).clone();
            if st.display == DisplayV2::None {
                return;
            }
            let nl = ctx.layouts.get(id).cloned().unwrap_or_default();
            if !nl.placed {
                let kids = collect_composed_children(ctx.doc, &ctx.styles, id);
                let next_frame = frame.next_depth();
                for cid in kids {
                    emit_node_scene(ctx, cid, &next_frame);
                }
                return;
            }

            let is_untransformed_fixed =
                st.position == PositionV2::Fixed && frame.fixed_cb.is_none();
            let (cb_x, cb_y, cb_tx, cb_ty) = if is_untransformed_fixed {
                (0.0, 0.0, frame.fixed_tx, frame.fixed_ty)
            } else {
                ctx.origins.get(nl.cb_node).copied().unwrap_or((0.0, 0.0, 0, 0))
            };
            let eff_clip = if is_untransformed_fixed { None } else { frame.clip };
            let eff_ellipsis = if is_untransformed_fixed { false } else { frame.ellipsis };

            let bx_f = cb_x + nl.location.x;
            let by_f = cb_y + nl.location.y;
            let bw = nl.size.width.round().max(0.0) as u32;
            let bh = nl.size.height.round().max(0.0) as u32;

            let mut bx_i = bx_f.round() as i32;
            let mut by_i = by_f.round() as i32;
            let mut raw_bx_f = bx_f;
            let mut raw_by_f = by_f;
            let mut rel_dx = 0i32;
            let mut rel_dy = 0i32;
            if st.position == PositionV2::Relative {
                rel_dx = st.left.or_else(|| st.right.map(|r| -r)).unwrap_or(0);
                rel_dy = st.top.or_else(|| st.bottom.map(|b| -b)).unwrap_or(0);
            } else if st.position == PositionV2::Sticky {
                let sticky_bounds = frame.flow_cb.unwrap_or(RectU32 {
                    x: 0,
                    y: 0,
                    w: ctx.env.viewport_w,
                    h: ctx.env.viewport_h,
                });
                let bx_u = bx_i.max(0) as u32;
                let by_u = by_i.max(0) as u32;
                let (sx, sy) = resolve_sticky_pos(
                    bx_u, by_u, bw, bh, sticky_bounds, &st, ctx.env.scroll_y,
                );
                bx_i = sx as i32;
                by_i = sy as i32;
                raw_bx_f = bx_i as f32;
                raw_by_f = by_i as f32;
            }
            let (own_dx, own_dy) = compute_transform_delta(bw, bh, &st);
            let total_tx = cb_tx.saturating_add(own_dx).saturating_add(rel_dx);
            let total_ty = cb_ty.saturating_add(own_dy).saturating_add(rel_dy);
            let screen_x_i = bx_i.saturating_add(total_tx);
            let screen_y_i = by_i.saturating_add(total_ty);
            let raw_x = raw_bx_f + total_tx as f32;
            let raw_y = raw_by_f + total_ty as f32;

            if let Some(slot) = ctx.origins.get_mut(id) {
                *slot = (raw_bx_f, raw_by_f, total_tx, total_ty);
            }

            let node_opacity = frame.eff_opacity * st.opacity;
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

            let pad_l = st.padding[3].saturating_add(st.border_widths[3]);
            let pad_t = st.padding[0].saturating_add(st.border_widths[0]);
            let pad_r = st.padding[1].saturating_add(st.border_widths[1]);
            let pad_b = st.padding[2].saturating_add(st.border_widths[2]);
            let inner_w = bw.saturating_sub(pad_r).saturating_sub(pad_l);
            let inner_h = bh.saturating_sub(pad_t).saturating_sub(pad_b);
            let not_root = !matches!(el.tag.as_str(), "html" | "body");
            let zero_h_clip = st.overflow_hidden
                && not_root
                && inner_h == 0
                && (bh == 0 || st.height == Some(0) || st.max_height == Some(0));
            if !zero_h_clip {
                emit_element_self_paint(
                    ctx,
                    id,
                    &own_path,
                    screen_rect,
                    &st,
                    (eff_clip, eff_ellipsis, node_opacity),
                );
            }

            let (hx, hy, hw, hh, hit_clip) = if let Some(sr) = screen_rect {
                let hc = if (sr.w == 0 || sr.h == 0)
                    && eff_clip.is_some_and(|c| {
                        sr.x >= c.x
                            && sr.x <= c.x.saturating_add(c.w)
                            && sr.y >= c.y
                            && sr.y <= c.y.saturating_add(c.h)
                    })
                {
                    None
                } else {
                    eff_clip
                };
                (sr.x, sr.y, sr.w, sr.h, hc)
            } else {
                (0, 0, 0, 0, None)
            };
            ctx.push_hit(
                &own_path,
                hit_clip,
                HitRegion {
                    node_id: id,
                    x: hx,
                    y: hy,
                    w: hw,
                    h: hh,
                    raw_x,
                    raw_y,
                    raw_w: nl.size.width.max(0.0),
                    raw_h: nl.size.height.max(0.0),
                    role: el.tag.clone(),
                },
            );
            if zero_h_clip {
                ctx.push_clip(id, RectU32 { x: 0, y: 0, w: 0, h: 0 });
                return;
            }
            let inner = RectU32 {
                x: bx_i.max(0) as u32 + pad_l,
                y: by_i.max(0) as u32 + pad_t,
                w: inner_w,
                h: inner_h,
            };
            let screen_inner = clip_signed_rect_to_u32(
                screen_x_i.saturating_add(pad_l as i32),
                screen_y_i.saturating_add(pad_t as i32),
                inner_w,
                inner_h,
            );

            let has_v_bound = st.height.is_some()
                || st.height_pct.is_some()
                || st.height_calc.is_some()
                || st.max_height.is_some()
                || st.max_height_pct.is_some()
                || nl.content_size.height > nl.size.height + 1.0;
            let hard_clip = st.overflow_hidden
                && not_root
                && has_v_bound
                && bw > 0
                && bh > 0
                && bh < ctx.env.viewport_h;
            let narrow_horiz_clip = !hard_clip
                && st.overflow_hidden
                && not_root
                && st.height.is_none()
                && bw > 0
                && bw < ctx.env.viewport_w
                && bh > 0;
            let clip_box = if hard_clip {
                screen_rect
            } else if narrow_horiz_clip {
                screen_rect.map(|sr| RectU32 { x: sr.x, y: sr.y, w: sr.w, h: u32::MAX / 2 })
            } else {
                None
            };
            let child_clip = if hard_clip || narrow_horiz_clip {
                let eff = clip_box
                    .and_then(|r| eff_clip.map_or(Some(r), |pc| rect_intersect(r, pc)))
                    .unwrap_or(RectU32 { x: 0, y: 0, w: 0, h: 0 });
                ctx.push_clip(id, eff);
                Some(eff)
            } else {
                eff_clip
            };
            let child_ellipsis = st.text_ellipsis || eff_ellipsis;
            let next_flow_cb = if inner.h > 0 { Some(inner) } else { frame.flow_cb };
            let (fixed_cb, fixed_tx, fixed_ty) = if st.has_transform {
                let layout_rect = RectU32 {
                    x: bx_i.max(0) as u32,
                    y: by_i.max(0) as u32,
                    w: bw,
                    h: bh,
                };
                (Some(layout_rect), total_tx, total_ty)
            } else {
                (frame.fixed_cb, frame.fixed_tx, frame.fixed_ty)
            };
            let child_frame = FrameCtx {
                stack: child_stack,
                clip: child_clip,
                flow_cb: next_flow_cb,
                ellipsis: child_ellipsis,
                depth: frame.depth.saturating_add(1),
                eff_opacity: node_opacity,
                tx: total_tx,
                ty: total_ty,
                fixed_cb,
                fixed_tx,
                fixed_ty,
            };

            let can_paint = !st.visibility_hidden && node_opacity > 0.001;
            if el.tag == "img" {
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
                return;
            }
            if el.tag == "svg" {
                if can_paint {
                    if let Some(ir) = screen_inner.filter(|r| r.w > 0 && r.h > 0) {
                        if eff_clip.is_none_or(|c| rect_intersect(ir, c).is_some()) {
                            for cmd in compile_svg_element_styled(
                                ctx.doc,
                                id,
                                ir,
                                st.color,
                                Some(&ctx.styles),
                            ) {
                                ctx.push_paint_opacity(
                                    id,
                                    &own_path,
                                    child_clip,
                                    child_ellipsis,
                                    node_opacity,
                                    cmd,
                                );
                            }
                        }
                    }
                }
                return;
            }
            if matches!(el.tag.as_str(), "input" | "textarea" | "select") {
                let is_placeholder = el.value.is_empty();
                let txt = if !is_placeholder {
                    el.value.as_str()
                } else {
                    ctx.doc.get_attr(id, "placeholder").unwrap_or("")
                };
                if can_paint && !txt.is_empty() {
                    if let Some(ir) = screen_inner {
                        let text_y = if el.tag == "textarea" {
                            ir.y
                        } else {
                            ir.y.saturating_add(ir.h.saturating_sub(st.font_size) / 2)
                        };
                        let text_color = if is_placeholder {
                            muted_placeholder_color(st.color, st.background)
                        } else {
                            st.color
                        };
                        ctx.push_paint_opacity(
                            id,
                            &own_path,
                            child_clip,
                            child_ellipsis,
                            node_opacity,
                            PaintCmd::TextRun {
                                x: ir.x,
                                y: text_y,
                                text: txt.to_string(),
                                color: text_color,
                                font_size: st.font_size,
                                bold: st.font_bold,
                            },
                        );
                    }
                }
                return;
            }

            if !nl.text_runs.is_empty() {
                emit_solved_text_runs(
                    ctx,
                    &nl.text_runs,
                    &own_path,
                    (bx_i as f32, by_i as f32, total_tx, total_ty),
                    &child_frame,
                    &st,
                );
            }

            let kids = collect_composed_children(ctx.doc, &ctx.styles, id);
            for cid in kids {
                emit_node_scene(ctx, cid, &child_frame);
            }
        }
    }
}

fn emit_solved_text_runs(
    ctx: &mut SceneCtx<'_>,
    runs: &[crate::css::solver::types::SolvedTextRun],
    paint_path: &StackPath,
    origin: (f32, f32, i32, i32),
    frame: &FrameCtx,
    container_st: &StyleV2,
) {
    let (bx_f, by_f, total_tx, total_ty) = origin;
    for run in runs {
        let rst = ctx.style(run.node_id).clone();
        if rst.visibility_hidden || frame.eff_opacity <= 0.001 {
            continue;
        }
        let Some(col) = scale_color_opacity(rst.color, frame.eff_opacity) else {
            continue;
        };
        let use_ellipsis = rst.nowrap
            && (container_st.overflow_hidden || frame.clip.is_some())
            && (rst.text_ellipsis || container_st.text_ellipsis || frame.ellipsis);
        let max_w = run.max_w.round().max(0.0) as u32;
        let text = if use_ellipsis
            && text_width_px_styled(&run.text, rst.font_size, rst.font_bold, rst.font_mono) > max_w
        {
            truncate_text_ellipsis(&run.text, rst.font_size, rst.font_bold, max_w)
        } else {
            run.text.clone()
        };
        let lw = text_width_px_styled(&text, rst.font_size, rst.font_bold, rst.font_mono);
        let lead = rst.line_height.saturating_sub(rst.font_size) / 2;
        let sx_i = (bx_f + run.x).round() as i32 + total_tx;
        let sy_i = ((by_f + run.y).round() as i32)
            .saturating_add(lead as i32)
            .saturating_add(total_ty);
        if !is_offscreen_neg(sx_i, sy_i, lw, rst.font_size) {
            let px = if sx_i < 0 { 0 } else { sx_i as u32 };
            let py = if sy_i < 0 { 0 } else { sy_i as u32 };
            ctx.push_paint_for(
                run.node_id,
                paint_path,
                frame.clip,
                use_ellipsis,
                PaintCmd::TextRun {
                    x: px,
                    y: py,
                    text,
                    color: col,
                    font_size: rst.font_size,
                    bold: rst.font_bold,
                },
            );
        }
    }
}

fn muted_placeholder_color(fg: ColorRgba, bg: ColorRgba) -> ColorRgba {
    let target = if bg.a > 0 && bg != fg {
        bg
    } else {
        let lum = (u16::from(fg.r) * 299 + u16::from(fg.g) * 587 + u16::from(fg.b) * 114) / 1000;
        if lum < 128 {
            ColorRgba { r: 226, g: 232, b: 240, a: fg.a }
        } else {
            ColorRgba { r: 30, g: 41, b: 59, a: fg.a }
        }
    };
    let mix = |a: u8, b: u8| -> u8 { ((u16::from(a) * 11 + u16::from(b) * 9) / 20) as u8 };
    let mut out = ColorRgba {
        r: mix(fg.r, target.r),
        g: mix(fg.g, target.g),
        b: mix(fg.b, target.b),
        a: fg.a,
    };
    if out == fg {
        out.r = if out.r < 128 { out.r.saturating_add(48) } else { out.r.saturating_sub(48) };
    }
    out
}

const MAX_BG_SVG_BYTES: usize = 256 * 1024;
const MAX_BG_SVG_DIM: u32 = 4096;
const MAX_BG_SVG_PIXELS: u64 = 16_777_216;

fn decode_svg_data_uri(uri: &str) -> Option<String> {
    let plen = DATA_SVG_PREFIX.len();
    let rest = uri
        .get(..plen)
        .filter(|h| h.eq_ignore_ascii_case(DATA_SVG_PREFIX))
        .and_then(|_| uri.get(plen..))?;
    let (meta, payload) = rest.split_once(',')?;
    let is_b64 = meta.split(';').any(|p| p.trim().eq_ignore_ascii_case("base64"));
    let bytes = if is_b64 {
        decode_base64_bounded(payload, MAX_BG_SVG_BYTES).ok()?
    } else {
        decode_percent_bounded(payload, MAX_BG_SVG_BYTES).ok()?
    };
    String::from_utf8(bytes).ok()
}

fn emit_bg_image_paint(
    ctx: &mut SceneCtx<'_>,
    id: NodeId,
    own_path: &StackPath,
    sr: RectU32,
    st: &StyleV2,
    paint_ctx: (Option<RectU32>, bool, f32),
) {
    let (clip, ellipsis, node_opacity) = paint_ctx;
    match &st.bg_image {
        BgImageV2::None => {}
        BgImageV2::GradientColor(gc) => {
            if let Some(bg) = scale_color_opacity(*gc, node_opacity) {
                ctx.push_paint_for(
                    id,
                    own_path,
                    clip,
                    ellipsis,
                    PaintCmd::FillRect { rect: sr, color: bg, radius: st.border_radius },
                );
            }
        }
        BgImageV2::SvgData(uri) => {
            if sr.w == 0 || sr.h == 0 {
                return;
            }
            let bg_clip = match clip {
                Some(c) => rect_intersect(sr, c),
                None => Some(sr),
            };
            let Some(bg_clip_rect) = bg_clip else { return };
            let eff_w = sr.w.min(MAX_BG_SVG_DIM);
            let eff_h = sr.h.min(MAX_BG_SVG_DIM);
            if u64::from(eff_w).saturating_mul(u64::from(eff_h)) > MAX_BG_SVG_PIXELS {
                return;
            }
            let Some(svg_xml) = decode_svg_data_uri(uri) else { return };
            let mut svg_doc = crate::html5_tree::parse_html5(&svg_xml);
            let Some(svg_id) = (0..svg_doc.nodes.len())
                .find(|&nid| svg_doc.element(nid).is_some_and(|e| e.tag == "svg"))
            else {
                return;
            };
            if st.bg_size != BgSizeV2::Auto || st.bg_pos.is_some() {
                let (ax, ay) = st.bg_pos.unwrap_or((0, 0));
                let x_tok = match ax { 0 => "xMin", 1 => "xMid", _ => "xMax" };
                let y_tok = match ay { 0 => "YMin", 1 => "YMid", _ => "YMax" };
                let mode_tok = if st.bg_size == BgSizeV2::Cover { "slice" } else { "meet" };
                svg_doc.set_attr(svg_id, "preserveaspectratio", &format!("{x_tok}{y_tok} {mode_tok}"));
            }
            let dst = RectU32 { x: sr.x, y: sr.y, w: eff_w, h: eff_h };
            for cmd in compile_svg_element_with_color(&svg_doc, svg_id, dst, st.color) {
                ctx.push_paint_opacity(id, own_path, Some(bg_clip_rect), ellipsis, node_opacity, cmd);
            }
        }
    }
}

fn emit_element_self_paint(
    ctx: &mut SceneCtx<'_>,
    id: NodeId,
    own_path: &StackPath,
    screen_rect: Option<RectU32>,
    st: &StyleV2,
    paint_ctx: (Option<RectU32>, bool, f32),
) {
    let (clip, ellipsis, node_opacity) = paint_ctx;
    let Some(sr) = screen_rect else { return };
    if st.visibility_hidden || node_opacity <= 0.001 {
        return;
    }
    if let Some(bg) = scale_color_opacity(st.background, node_opacity) {
        ctx.push_paint_for(
            id,
            own_path,
            clip,
            ellipsis,
            PaintCmd::FillRect { rect: sr, color: bg, radius: st.border_radius },
        );
    }
    emit_bg_image_paint(ctx, id, own_path, sr, st, paint_ctx);
    let [bt, br, bb, bl] = st.border_widths;
    let has_any_side = bt > 0 || br > 0 || bb > 0 || bl > 0;
    if has_any_side || st.border_width > 0 {
        if let Some(bc) = st.border_color.and_then(|c| scale_color_opacity(c, node_opacity)) {
            if !has_any_side || (bt == br && br == bb && bb == bl) {
                ctx.push_paint_for(
                    id,
                    own_path,
                    clip,
                    ellipsis,
                    PaintCmd::StrokeRect { rect: sr, color: bc, radius: st.border_radius },
                );
            } else {
                let emit_strip = |ctx: &mut SceneCtx<'_>, rect: RectU32| {
                    if rect.w > 0 && rect.h > 0 {
                        ctx.push_paint_for(
                            id,
                            own_path,
                            clip,
                            ellipsis,
                            PaintCmd::FillRect { rect, color: bc, radius: 0 },
                        );
                    }
                };
                if bt > 0 {
                    let h = bt.min(sr.h);
                    emit_strip(ctx, RectU32 { x: sr.x, y: sr.y, w: sr.w, h });
                }
                if bb > 0 {
                    let h = bb.min(sr.h);
                    emit_strip(
                        ctx,
                        RectU32 {
                            x: sr.x,
                            y: sr.y.saturating_add(sr.h.saturating_sub(h)),
                            w: sr.w,
                            h,
                        },
                    );
                }
                if bl > 0 {
                    let w = bl.min(sr.w);
                    emit_strip(ctx, RectU32 { x: sr.x, y: sr.y, w, h: sr.h });
                }
                if br > 0 {
                    let w = br.min(sr.w);
                    emit_strip(
                        ctx,
                        RectU32 {
                            x: sr.x.saturating_add(sr.w.saturating_sub(w)),
                            y: sr.y,
                            w,
                            h: sr.h,
                        },
                    );
                }
            }
        }
    }
}
