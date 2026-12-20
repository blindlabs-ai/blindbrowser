//! W3C CSS 2.1 Block Formatting Context, Margin Collapsing, and Inline/Float Layout.

use crate::css::float_shelf::{
    inline_ends_with_collapsible_ws, step_text_ifc, FloatRect, FloatShelf, IfcState,
};
use crate::css_cascade::{ClearV2, DisplayV2, FloatV2, StyleV2};
use crate::css_text::space_width_px;
use crate::html_dom::{NodeId, NodeKind};

use super::solver_style::SolverStyle;
use super::types::{
    apply_min_max_opt, establishes_bfc_v2, is_out_of_flow, resolve_margin,
    AvailableSpace, CollapsibleMarginSet, LayoutInput, LayoutOutput, PendingOof, Point, Rect,
    RunMode, Size, SizingMode, SolvedTextRun, SolverCtx,
};
use super::{compute_layout_depth, shift_pending_oof};

pub(crate) fn is_ws_text_node(ctx: &SolverCtx<'_>, id: NodeId) -> bool {
    let st = ctx.style(id);
    if st.preserve_newlines {
        return false;
    }
    matches!(
        ctx.doc.node(id).map(|n| &n.kind),
        Some(NodeKind::Text(t))
            if t.bytes().all(|b| matches!(b, b' ' | b'\t' | b'\n' | b'\r' | 0x0C))
    )
}

fn is_inline_level(ctx: &SolverCtx<'_>, id: NodeId, st: &StyleV2) -> bool {
    if matches!(ctx.doc.node(id).map(|n| &n.kind), Some(NodeKind::Text(_))) {
        return !is_ws_text_node(ctx, id);
    }
    matches!(
        st.display,
        DisplayV2::Inline | DisplayV2::InlineBlock | DisplayV2::InlineTable
    ) || st.inline_flex
}

fn stretches_in_block(st: &StyleV2, tag: &str) -> bool {
    if st.fit_content || st.inline_flex {
        return false;
    }
    if matches!(
        st.display,
        DisplayV2::InlineBlock
            | DisplayV2::Inline
            | DisplayV2::Table
            | DisplayV2::InlineTable
            | DisplayV2::Flex
            | DisplayV2::Grid
    ) {
        return false;
    }
    !matches!(tag, "img" | "svg" | "canvas" | "input" | "textarea" | "select")
}

struct BlockChildPlan {
    id: NodeId,
    is_oof: bool,
    is_fixed: bool,
    is_bfc: bool,
    clear_mode: ClearV2,
    clear_before: ClearV2,
    definite_height: bool,
    auto_stretch: bool,
    pb_w: f32,
    min_w: Option<f32>,
    max_w: Option<f32>,
    out: LayoutOutput,
    exported: Vec<FloatRect>,
    margin: Rect<Option<f32>>,
    x: f32,
    y: f32,
}

fn block_box_mode(
    st: &StyleV2,
    input: LayoutInput,
    pb: Size<f32>,
) -> (bool, bool, Option<f32>, Option<f32>, AvailableSpace) {
    let is_fit_shrink = st.fit_content
        || (matches!(st.display, DisplayV2::InlineBlock | DisplayV2::Inline)
            && input.known_dimensions.width.is_none())
        || ((st.float_mode != FloatV2::None || is_out_of_flow(st))
            && input.known_dimensions.width.is_none());
    let is_shrink = is_fit_shrink || input.sizing_mode == SizingMode::ContentSize;
    let child_parent_w = if st.display == DisplayV2::Inline {
        input.parent_size.width
    } else {
        match input.known_dimensions.width {
            Some(w) => Some((w - pb.width).max(0.0)),
            None if !is_shrink => match input.available_space.width {
                AvailableSpace::Definite(w) => Some((w - pb.width).max(0.0)),
                _ => None,
            },
            None => None,
        }
    };
    let child_parent_h = if st.display == DisplayV2::Inline {
        input.parent_size.height
    } else if input.definite_height {
        input.known_dimensions.height.map(|h| (h - pb.height).max(0.0))
    } else {
        None
    };
    let child_avail_h = match child_parent_h {
        Some(h) => AvailableSpace::Definite(h),
        None => input.available_space.height.map_definite(|h| (h - pb.height).max(0.0)),
    };
    (is_fit_shrink, is_shrink, child_parent_w, child_parent_h, child_avail_h)
}

fn measure_block_child(
    ctx: &mut SolverCtx<'_>,
    cid: NodeId,
    c_in_shelf: FloatShelf,
    c_bfc: bool,
    mut c_in: LayoutInput,
    c_avail_w: AvailableSpace,
    c_min_w: Option<f32>,
    c_max_w: Option<f32>,
    c_pb_w: f32,
    shrink_child: bool,
    depth: usize,
) -> (LayoutOutput, Vec<FloatRect>) {
    if shrink_child {
        c_in.sizing_mode = SizingMode::ContentSize;
        c_in.axis = super::types::RequestedAxis::Horizontal;
        c_in.available_space.width =
            c_avail_w.map_definite(|aw| c_max_w.map_or(aw, |mw| aw.min(mw)));
    }
    let (mut out, exp) = call_with_float_shelf(ctx, cid, c_in_shelf, c_bfc, c_in, depth);
    if shrink_child {
        let mut w = apply_min_max_opt(out.size.width, c_min_w, c_max_w).max(c_pb_w);
        if let AvailableSpace::Definite(aw) = c_avail_w {
            if c_min_w.is_none() {
                w = w.min(aw.max(c_pb_w));
            }
        }
        out.size.width = w;
    }
    (out, exp)
}

fn take_shelf(ctx: &mut SolverCtx<'_>, is_bfc: bool, pb_l: f32, pb_t: f32) -> (FloatShelf, usize) {
    let shelf = if is_bfc {
        ctx.float_shelf = FloatShelf::new();
        FloatShelf::new()
    } else {
        let raw = core::mem::take(&mut ctx.float_shelf);
        if raw.is_empty() || (pb_l == 0.0 && pb_t == 0.0) {
            raw
        } else {
            raw.translate_from_parent(pb_l.round() as i32, pb_t.round() as i32)
        }
    };
    let inherited = shelf.items.len();
    (shelf, inherited)
}

fn finish_shelf(ctx: &mut SolverCtx<'_>, is_bfc: bool, shelf: &FloatShelf, inherited: usize, pb_l: f32, pb_t: f32) {
    if !is_bfc {
        ctx.float_export = shelf.export_since(inherited, pb_l.round() as i32, pb_t.round() as i32);
    } else {
        ctx.float_export.clear();
    }
}

fn call_with_float_shelf(
    ctx: &mut SolverCtx<'_>,
    id: NodeId,
    in_shelf: FloatShelf,
    c_bfc: bool,
    c_in: LayoutInput,
    depth: usize,
) -> (LayoutOutput, Vec<FloatRect>) {
    let prev = core::mem::replace(&mut ctx.float_shelf, in_shelf);
    ctx.float_export.clear();
    let out = compute_layout_depth(ctx, id, c_in, depth);
    let exported = if c_bfc {
        ctx.float_export.clear();
        Vec::new()
    } else {
        core::mem::take(&mut ctx.float_export)
    };
    ctx.float_shelf = prev;
    (out, exported)
}

pub(crate) fn compute_block_layout(
    ctx: &mut SolverCtx<'_>,
    id: NodeId,
    st: &StyleV2,
    tag: &str,
    is_doc: bool,
    input: LayoutInput,
    padding: Rect<f32>,
    border: Rect<f32>,
    min_sz: Size<Option<f32>>,
    max_sz: Size<Option<f32>>,
    depth: usize,
) -> LayoutOutput {
    let _ = max_sz;
    let children = ctx.composed_children(id);
    let mut has_inline_or_float = false;
    for &cid in &children {
        let Some(node) = ctx.doc.node(cid) else { continue };
        if matches!(node.kind, NodeKind::Comment(_)) {
            continue;
        }
        let cst = ctx.style(cid);
        if cst.display == DisplayV2::None {
            continue;
        }
        if is_out_of_flow(cst) {
            continue;
        }
        if cst.float_mode != FloatV2::None || is_inline_level(ctx, cid, cst) {
            has_inline_or_float = true;
            break;
        }
    }

    if has_inline_or_float {
        return compute_ifc_block_layout(
            ctx, id, st, tag, is_doc, &children, input, padding, border, depth,
        );
    }

    compute_pure_block_layout(
        ctx, id, st, tag, is_doc, &children, input, padding, border, min_sz, depth,
    )
}

fn compute_pure_block_layout(
    ctx: &mut SolverCtx<'_>,
    id: NodeId,
    st: &StyleV2,
    tag: &str,
    is_doc: bool,
    children: &[NodeId],
    input: LayoutInput,
    padding: Rect<f32>,
    border: Rect<f32>,
    min_sz: Size<Option<f32>>,
    depth: usize,
) -> LayoutOutput {
    let pb = Size {
        width: padding.sum_h() + border.sum_h(),
        height: padding.sum_v() + border.sum_v(),
    };
    let pb_l = border.left + padding.left;
    let pb_t = border.top + padding.top;

    let (is_fit_shrink, is_shrink, child_parent_w, child_parent_h, child_avail_h) =
        block_box_mode(st, input, pb);

    let avail_inner_w = match input.known_dimensions.width {
        Some(w) => AvailableSpace::Definite((w - pb.width).max(0.0)),
        None => match input.available_space.width {
            AvailableSpace::Definite(w) => AvailableSpace::Definite((w - pb.width).max(0.0)),
            other => other,
        },
    };

    let is_bfc = is_doc || establishes_bfc_v2(st, tag);
    let (mut shelf, inherited_len) = take_shelf(ctx, is_bfc, pb_l, pb_t);
    let perform = input.run_mode == RunMode::PerformLayout;
    let base_shelf = if perform && !shelf.is_empty() {
        shelf.clone()
    } else {
        FloatShelf::new()
    };
    let collapse_top_with_kids = input.vertical_margins_are_collapsible.0
        && !is_bfc
        && padding.top == 0.0
        && border.top == 0.0
        && !input.definite_height
        && min_sz.height.is_none();
    let collapse_bot_with_kids = input.vertical_margins_are_collapsible.1
        && !is_bfc
        && padding.bottom == 0.0
        && border.bottom == 0.0
        && input.known_dimensions.height.is_none()
        && min_sz.height.is_none();

    let mut plans: Vec<BlockChildPlan> = Vec::with_capacity(children.len());
    let mut max_outer_w = 0.0f32;
    let mut first_baseline = None;

    for &cid in children {
        let Some(node) = ctx.doc.node(cid) else { continue };
        if matches!(node.kind, NodeKind::Comment(_)) || is_ws_text_node(ctx, cid) {
            continue;
        }
        let cst = ctx.style(cid).clone();
        if cst.display == DisplayV2::None {
            continue;
        }
        if is_out_of_flow(&cst) {
            plans.push(BlockChildPlan {
                id: cid,
                is_oof: true,
                is_fixed: cst.position == crate::css_cascade::PositionV2::Fixed,
                is_bfc: true,
                clear_mode: ClearV2::None,
                clear_before: ClearV2::None,
                definite_height: false,
                auto_stretch: false,
                pb_w: 0.0,
                min_w: None,
                max_w: None,
                out: LayoutOutput::default(),
                exported: Vec::new(),
                margin: Rect { top: Some(0.0), right: Some(0.0), bottom: Some(0.0), left: Some(0.0) },
                x: 0.0,
                y: 0.0,
            });
            continue;
        }
        let cm = resolve_margin(&cst, child_parent_w);
        let ml = cm.left.unwrap_or(0.0);
        let mr = cm.right.unwrap_or(0.0);
        let c_avail_w = avail_inner_w.map_definite(|w| (w - ml - mr).max(0.0));

        let c_tag = match &node.kind {
            NodeKind::Element(el) => el.tag.as_str(),
            _ => "",
        };
        let c_pb = Size {
            width: super::types::resolve_padding(&cst, child_parent_w).sum_h()
                + super::types::resolve_border(&cst).sum_h(),
            height: super::types::resolve_padding(&cst, child_parent_w).sum_v()
                + super::types::resolve_border(&cst).sum_v(),
        };
        let c_st = SolverStyle::from_v2(&cst);
        let (c_sk_raw, c_min_raw, c_max_raw) = c_st.resolve_dims(
            Size { width: child_parent_w, height: child_parent_h },
            c_pb,
        );
        let c_style_known = c_st.apply_ar(c_sk_raw, c_pb);
        let c_min = c_st.apply_ar(c_min_raw, c_pb);
        let c_max = c_st.apply_ar(c_max_raw, c_pb);
        let c_known_w = if let Some(sw) = c_style_known.width {
            Some(sw)
        } else if let AvailableSpace::Definite(aw) = c_avail_w {
            if !is_shrink && stretches_in_block(&cst, c_tag) {
                Some(apply_min_max_opt(aw, c_min.width, c_max.width).max(c_pb.width))
            } else {
                None
            }
        } else {
            None
        };

        let auto_stretch = c_known_w.is_none() && stretches_in_block(&cst, c_tag);
        let c_in = LayoutInput {
            run_mode: RunMode::ComputeSize,
            sizing_mode: SizingMode::InherentSize,
            axis: super::types::RequestedAxis::Both,
            known_dimensions: Size { width: c_known_w, height: None },
            parent_size: Size { width: child_parent_w, height: child_parent_h },
            available_space: Size { width: c_avail_w, height: child_avail_h },
            vertical_margins_are_collapsible: (true, true),
            definite_height: c_style_known.height.is_some(),
        };
        let c_bfc = establishes_bfc_v2(&cst, c_tag);
        let (out, exported) = measure_block_child(
            ctx, cid, FloatShelf::new(), c_bfc, c_in, c_avail_w,
            c_min.width, c_max.width, c_pb.width, is_shrink && auto_stretch, depth + 1,
        );
        if first_baseline.is_none() {
            first_baseline = out.first_baseline_y;
        }
        max_outer_w = max_outer_w.max(out.size.width + ml + mr);
        plans.push(BlockChildPlan {
            id: cid,
            is_oof: false,
            is_fixed: false,
            is_bfc: c_bfc,
            clear_mode: cst.clear_mode,
            clear_before: cst.clear_before,
            definite_height: c_style_known.height.is_some(),
            auto_stretch,
            pb_w: c_pb.width,
            min_w: c_min.width,
            max_w: c_max.width,
            out,
            exported,
            margin: cm,
            x: 0.0,
            y: 0.0,
        });
    }

    let final_w = input.known_dimensions.width.unwrap_or_else(|| {
        if is_fit_shrink {
            let w = max_outer_w + pb.width;
            match input.available_space.width {
                AvailableSpace::Definite(aw) => {
                    let min_c = if w > aw {
                        let mut min_outer = 0.0f32;
                        for p in &plans {
                            if p.is_oof {
                                continue;
                            }
                            let ml = p.margin.left.unwrap_or(0.0);
                            let mr = p.margin.right.unwrap_or(0.0);
                            let c_in = LayoutInput {
                                run_mode: RunMode::ComputeSize,
                                sizing_mode: SizingMode::InherentSize,
                                axis: super::types::RequestedAxis::Horizontal,
                                known_dimensions: Size { width: None, height: None },
                                parent_size: Size { width: child_parent_w, height: child_parent_h },
                                available_space: Size {
                                    width: AvailableSpace::MinContent,
                                    height: child_avail_h,
                                },
                                vertical_margins_are_collapsible: (true, true),
                                definite_height: p.definite_height,
                            };
                            let (m, _) = call_with_float_shelf(
                                ctx,
                                p.id,
                                FloatShelf::new(),
                                true,
                                c_in,
                                depth + 1,
                            );
                            min_outer = min_outer.max(m.size.width + ml + mr);
                        }
                        min_outer + pb.width
                    } else {
                        pb.width
                    };
                    w.min(aw).max(min_c).max(pb.width)
                }
                _ => w.max(pb.width),
            }
        } else if is_shrink {
            (max_outer_w + pb.width).max(pb.width)
        } else {
            match input.available_space.width {
                AvailableSpace::Definite(aw) => aw.max(pb.width),
                AvailableSpace::MinContent | AvailableSpace::MaxContent => {
                    (max_outer_w + pb.width).max(pb.width)
                }
            }
        }
    });
    let eff_inner_w = (final_w - pb.width).max(0.0);

    let mut top_margin = CollapsibleMarginSet::ZERO;
    let mut active_margin = CollapsibleMarginSet::ZERO;
    let mut cur_y = pb_t;
    if st.clear_before != ClearV2::None {
        cur_y = cur_y.max(pb_t + shelf.clear_y(st.clear_before) as f32);
    }
    let mut first_inflow_seen = false;
    let mut all_collapsed_through = true;

    for p in &mut plans {
        if p.is_oof {
            p.x = pb_l;
            p.y = if !first_inflow_seen && collapse_top_with_kids {
                pb_t
            } else {
                cur_y + active_margin.resolve()
            };
            continue;
        }
        let c_top_m = CollapsibleMarginSet::from_margin(p.margin.top.unwrap_or(0.0))
            .collapse_with(p.out.top_margin);
        let c_bot_m = CollapsibleMarginSet::from_margin(p.margin.bottom.unwrap_or(0.0))
            .collapse_with(p.out.bottom_margin);
        let cleared_rel = shelf.clear_y(p.clear_mode).max(shelf.clear_y(p.clear_before));
        let cleared_abs = pb_t + cleared_rel as f32;

        if !first_inflow_seen && collapse_top_with_kids {
            let m_top = top_margin.collapse_with(c_top_m);
            if cleared_rel > 0 && cleared_abs > cur_y + m_top.resolve() {
                first_inflow_seen = true;
                all_collapsed_through = false;
                cur_y = cleared_abs;
                p.y = cur_y;
                cur_y += p.out.size.height;
                active_margin = c_bot_m;
            } else {
                top_margin = m_top;
                if p.out.margins_can_collapse_through {
                    top_margin = top_margin.collapse_with(c_bot_m);
                    p.y = pb_t;
                } else {
                    first_inflow_seen = true;
                    all_collapsed_through = false;
                    p.y = pb_t;
                    cur_y = pb_t + p.out.size.height;
                    active_margin = c_bot_m;
                }
            }
        } else {
            first_inflow_seen = true;
            let combined = active_margin.collapse_with(c_top_m);
            if cleared_rel > 0 && cleared_abs > cur_y + combined.resolve() {
                all_collapsed_through = false;
                cur_y = cleared_abs;
                p.y = cur_y;
                cur_y += p.out.size.height;
                active_margin = c_bot_m;
            } else if p.out.margins_can_collapse_through {
                active_margin = combined.collapse_with(c_bot_m);
                p.y = cur_y + combined.resolve();
            } else {
                all_collapsed_through = false;
                cur_y += combined.resolve();
                p.y = cur_y;
                cur_y += p.out.size.height;
                active_margin = c_bot_m;
            }
        }

        let rem_w = (eff_inner_w - p.out.size.width).max(0.0);
        p.x = match (p.margin.left, p.margin.right) {
            (None, None) => pb_l + rem_w / 2.0,
            (None, Some(mr)) => pb_l + (rem_w - mr).max(0.0),
            (Some(ml), _) => pb_l + ml,
        };
        if !p.is_bfc && !p.exported.is_empty() {
            shelf.merge_shifted(
                &p.exported,
                (p.x - pb_l).round() as i32,
                (p.y - pb_t).round() as i32,
            );
        }
    }

    let bottom_margin = if collapse_bot_with_kids {
        active_margin
    } else {
        cur_y += active_margin.resolve();
        CollapsibleMarginSet::ZERO
    };

    let margins_can_collapse_through = all_collapsed_through
        && padding.sum_v() == 0.0
        && border.sum_v() == 0.0
        && input.known_dimensions.height.is_none()
        && min_sz.height.is_none()
        && !is_bfc;

    if margins_can_collapse_through && collapse_top_with_kids && collapse_bot_with_kids {
        let combined = top_margin.collapse_with(bottom_margin);
        top_margin = combined;
    }

    if perform {
        let mut perform_shelf = base_shelf;
        for p in &plans {
            if p.is_oof {
                ctx.pending_oof.push(PendingOof {
                    node_id: p.id,
                    static_pos: Point { x: p.x, y: p.y },
                    is_fixed: p.is_fixed,
                });
                continue;
            }
            let c_oof_start = ctx.pending_oof.len();
            let ml = p.margin.left.unwrap_or(0.0);
            let mr = p.margin.right.unwrap_or(0.0);
            let c_avail_w = avail_inner_w.map_definite(|w| (w - ml - mr).max(0.0));
            let c_in = LayoutInput {
                run_mode: RunMode::PerformLayout,
                sizing_mode: SizingMode::InherentSize,
                axis: super::types::RequestedAxis::Both,
                known_dimensions: Size {
                    width: Some(if is_fit_shrink && p.auto_stretch {
                        apply_min_max_opt(
                            (eff_inner_w - ml - mr).max(0.0),
                            p.min_w,
                            p.max_w,
                        )
                        .max(p.pb_w)
                    } else {
                        p.out.size.width
                    }),
                    height: Some(p.out.size.height),
                },
                parent_size: Size { width: child_parent_w, height: child_parent_h },
                available_space: Size { width: c_avail_w, height: child_avail_h },
                vertical_margins_are_collapsible: (true, true),
                definite_height: p.definite_height,
            };
            let dx = (p.x - pb_l).round() as i32;
            let dy = (p.y - pb_t).round() as i32;
            let c_in_shelf = if p.is_bfc || perform_shelf.is_empty() {
                FloatShelf::new()
            } else {
                perform_shelf.translate_from_parent(dx, dy)
            };
            let (_, c_exp) = call_with_float_shelf(ctx, p.id, c_in_shelf, p.is_bfc, c_in, depth + 1);
            if !p.is_bfc && !c_exp.is_empty() {
                perform_shelf.merge_shifted(&c_exp, dx, dy);
            }
            shift_pending_oof(ctx, c_oof_start, p.x, p.y);
            if let Some(slot) = ctx.layouts.get_mut(p.id) {
                slot.location = Point { x: p.x, y: p.y };
                slot.cb_node = id;
            }
        }
        shelf = perform_shelf;
    }

    let content_h = (cur_y - pb_t).max(0.0);
    let clear_end = if st.clear_after != ClearV2::None {
        shelf.clear_y(st.clear_after) as f32
    } else {
        0.0
    };
    let end_y = if is_bfc {
        content_h.max(shelf.max_bottom() as f32)
    } else {
        content_h.max(clear_end)
    };
    let final_h = input.known_dimensions.height.unwrap_or(end_y + pb.height);
    finish_shelf(ctx, is_bfc, &shelf, inherited_len, pb_l, pb_t);

    LayoutOutput {
        size: Size { width: final_w, height: final_h },
        content_size: Size { width: max_outer_w + pb.width, height: end_y + pb.height },
        first_baseline_y: first_baseline.map(|b| b + pb_t),
        top_margin,
        bottom_margin: if margins_can_collapse_through { top_margin } else { bottom_margin },
        margins_can_collapse_through,
    }
}

fn compute_ifc_block_layout(
    ctx: &mut SolverCtx<'_>,
    id: NodeId,
    st: &StyleV2,
    tag: &str,
    is_doc: bool,
    children: &[NodeId],
    input: LayoutInput,
    padding: Rect<f32>,
    border: Rect<f32>,
    depth: usize,
) -> LayoutOutput {
    let pb = Size {
        width: padding.sum_h() + border.sum_h(),
        height: padding.sum_v() + border.sum_v(),
    };
    let pb_l = border.left + padding.left;
    let pb_t = border.top + padding.top;
    let (is_fit_shrink, is_shrink, child_parent_w, child_parent_h, child_avail_h) =
        block_box_mode(st, input, pb);
    let is_bfc = is_doc || establishes_bfc_v2(st, tag);

    let inner_w_f = match input.known_dimensions.width {
        Some(w) => (w - pb.width).max(0.0),
        None => match input.available_space.width {
            AvailableSpace::Definite(w) => (w - pb.width).max(0.0),
            AvailableSpace::MinContent => 1.0,
            AvailableSpace::MaxContent => 10_000.0,
        },
    };
    let inner_w_u32 = inner_w_f.round().max(0.0) as u32;

    let (mut shelf, inherited_len) = take_shelf(ctx, is_bfc, pb_l, pb_t);
    let mut cur = IfcState {
        cy: 0,
        ix: 0,
        lh: 0,
        max_x: 0,
        pending_space: false,
    };
    let mut cur_y_f = 0.0f32;
    if st.clear_before != ClearV2::None {
        cur.cy = cur.cy.max(shelf.clear_y(st.clear_before));
        cur_y_f = cur.cy as f32;
    }
    let mut prev_mb = CollapsibleMarginSet::ZERO;
    let mut has_prev_block = false;
    let mut max_content_x = 0.0f32;
    let perform = input.run_mode == RunMode::PerformLayout;
    let mut runs_out: Vec<SolvedTextRun> = Vec::new();

    for (idx, &cid) in children.iter().enumerate() {
        let Some(node) = ctx.doc.node(cid) else { continue };
        if matches!(node.kind, NodeKind::Comment(_)) {
            continue;
        }
        let cst = ctx.style(cid).clone();
        if cst.display == DisplayV2::None {
            continue;
        }
        if is_out_of_flow(&cst) {
            if perform {
                ctx.pending_oof.push(PendingOof {
                    node_id: cid,
                    static_pos: Point { x: pb_l + cur.ix as f32, y: pb_t + cur.cy as f32 },
                    is_fixed: cst.position == crate::css_cascade::PositionV2::Fixed,
                });
            }
            continue;
        }

        if cst.float_mode != FloatV2::None {
            if cur.lh > 0 {
                cur.cy = cur.cy.saturating_add(cur.lh);
                cur.lh = 0;
                cur_y_f = cur_y_f.max(cur.cy as f32);
            }
            cur.pending_space = false;
            let start_y = (cur_y_f.round().max(0.0) as u32).max(shelf.clear_y(cst.clear_mode));
            let m_in = LayoutInput::measure(
                Size { width: None, height: None },
                Size { width: child_parent_w, height: child_parent_h },
                Size {
                    width: AvailableSpace::MaxContent,
                    height: child_avail_h,
                },
            );
            let (mut m_out, _) = call_with_float_shelf(
                ctx,
                cid,
                FloatShelf::new(),
                true,
                m_in,
                depth + 1,
            );
            if m_out.size.width > inner_w_f && inner_w_f > 0.0 {
                let wrap_in = LayoutInput::measure(
                    Size { width: None, height: None },
                    Size { width: child_parent_w, height: child_parent_h },
                    Size { width: AvailableSpace::Definite(inner_w_f), height: child_avail_h },
                );
                m_out = call_with_float_shelf(
                    ctx,
                    cid,
                    FloatShelf::new(),
                    true,
                    wrap_in,
                    depth + 1,
                )
                .0;
            }
            let cm = resolve_margin(&cst, child_parent_w);
            let mh = (cm.left.unwrap_or(0.0) + cm.right.unwrap_or(0.0)).round() as i32;
            let fw_u = m_out.size.width.round().max(0.0) as u32;
            let fmw = crate::css_layout::add_signed_u32(fw_u, mh);
            let (fx, fy) = shelf.place_float(cst.float_mode, start_y, 0, inner_w_u32, fmw);
            let fx_f = pb_l + fx as f32 + cm.left.unwrap_or(0.0);
            let fy_f = pb_t + fy as f32 + cm.top.unwrap_or(0.0);
            if perform {
                let c_oof_start = ctx.pending_oof.len();
                let l_in = LayoutInput::layout(
                    Size { width: Some(m_out.size.width), height: Some(m_out.size.height) },
                    Size { width: child_parent_w, height: child_parent_h },
                    Size { width: AvailableSpace::Definite(inner_w_f), height: child_avail_h },
                );
                let _ = call_with_float_shelf(
                    ctx,
                    cid,
                    FloatShelf::new(),
                    true,
                    l_in,
                    depth + 1,
                );
                shift_pending_oof(ctx, c_oof_start, fx_f, fy_f);
                if let Some(slot) = ctx.layouts.get_mut(cid) {
                    slot.location = Point { x: fx_f, y: fy_f };
                    slot.cb_node = id;
                }
            }
            let total_h = (m_out.size.height + cm.top.unwrap_or(0.0) + cm.bottom.unwrap_or(0.0))
                .round()
                .max(0.0) as u32;
            shelf.push(FloatRect {
                side: cst.float_mode,
                x: fx,
                y: fy,
                w: fmw,
                bottom: fy.saturating_add(total_h),
            });
            cur.ix = shelf.band_at(cur.cy, 0, inner_w_u32).0;
            max_content_x = max_content_x.max(fx as f32 + fmw as f32);
            continue;
        }

        if let NodeKind::Text(t) = &node.kind {
            if is_ws_text_node(ctx, cid) && cur.ix == 0 && cur.lh == 0 {
                continue;
            }
            let next_inline = children.get(idx + 1..).is_some_and(|rest| {
                rest.iter().any(|&nid| {
                    let nst = ctx.style(nid);
                    nst.display != DisplayV2::None
                        && nst.float_mode == FloatV2::None
                        && !is_out_of_flow(nst)
                        && (is_inline_level(ctx, nid, nst) || ctx.doc.element(nid).is_none())
                })
            });
            let prev_cy = cur.cy;
            let mut text_st = cst.clone();
            text_st.text_align = st.text_align;
            step_text_ifc(
                t,
                &text_st,
                0,
                inner_w_u32,
                0,
                &shelf,
                &mut cur,
                next_inline,
                |run, tx, ty, mw| {
                    if perform {
                        runs_out.push(SolvedTextRun {
                            node_id: cid,
                            x: pb_l + tx as f32,
                            y: pb_t + ty as f32,
                            max_w: mw as f32,
                            text: run,
                        });
                    }
                },
            );
            max_content_x = max_content_x.max(cur.max_x as f32);
            if cur.lh > 0 || cur.cy > prev_cy {
                cur_y_f = cur.cy as f32;
                prev_mb = CollapsibleMarginSet::ZERO;
                has_prev_block = false;
            }
            continue;
        }

        if is_inline_level(ctx, cid, &cst) {
            let avail_sub_w = match input.available_space.width {
                AvailableSpace::MinContent => AvailableSpace::MinContent,
                AvailableSpace::MaxContent => AvailableSpace::MaxContent,
                AvailableSpace::Definite(_) => AvailableSpace::Definite(inner_w_f),
            };
            let m_in = LayoutInput::measure(
                Size { width: None, height: None },
                Size { width: child_parent_w, height: child_parent_h },
                Size { width: avail_sub_w, height: child_avail_h },
            );
            let m_out = compute_layout_depth(ctx, cid, m_in, depth + 1);
            let cm = resolve_margin(&cst, child_parent_w);
            let ml = cm.left.unwrap_or(0.0);
            let mr = cm.right.unwrap_or(0.0);
            let wm = (m_out.size.width + ml + mr).round().max(0.0) as u32;
            let (mut band_l, band_r) = shelf.band_at(cur.cy, 0, inner_w_u32);
            if cur.ix < band_l {
                cur.ix = band_l;
            }
            let sp = if cur.pending_space && cur.ix > band_l {
                space_width_px(cst.font_size, cst.font_bold, cst.font_mono)
            } else {
                0
            };
            if !cst.nowrap && cur.ix > band_l && cur.ix.saturating_add(sp).saturating_add(wm) > band_r
            {
                cur.cy = cur.cy.saturating_add(cur.lh);
                cur_y_f = cur.cy as f32;
                let (nl, _) = shelf.band_at(cur.cy, 0, inner_w_u32);
                band_l = nl;
                cur.ix = band_l;
                cur.lh = 0;
                cur.pending_space = false;
            }
            if cur.pending_space && cur.ix > band_l {
                cur.ix = cur.ix.saturating_add(sp);
            }
            let cx = pb_l + cur.ix as f32 + ml;
            let cy = pb_t + cur.cy as f32 + cm.top.unwrap_or(0.0);
            if perform {
                let c_oof_start = ctx.pending_oof.len();
                let l_in = LayoutInput::layout(
                    Size { width: Some(m_out.size.width), height: Some(m_out.size.height) },
                    Size { width: child_parent_w, height: child_parent_h },
                    Size { width: avail_sub_w, height: child_avail_h },
                );
                let _ = call_with_float_shelf(
                    ctx,
                    cid,
                    FloatShelf::new(),
                    true,
                    l_in,
                    depth + 1,
                );
                shift_pending_oof(ctx, c_oof_start, cx, cy);
                if let Some(slot) = ctx.layouts.get_mut(cid) {
                    slot.location = Point { x: cx, y: cy };
                    slot.cb_node = id;
                }
            }
            cur.ix = cur.ix.saturating_add(wm);
            let full_h = (m_out.size.height + cm.top.unwrap_or(0.0) + cm.bottom.unwrap_or(0.0))
                .round()
                .max(0.0) as u32;
            cur.lh = cur.lh.max(full_h);
            cur.max_x = cur.max_x.max(cur.ix);
            max_content_x = max_content_x.max(cur.max_x as f32);
            prev_mb = CollapsibleMarginSet::ZERO;
            has_prev_block = false;
            cur.pending_space = inline_ends_with_collapsible_ws(ctx.doc, ctx.styles, cid);
            continue;
        }

        if cur.lh > 0 {
            cur.cy = cur.cy.saturating_add(cur.lh);
            cur.lh = 0;
            cur_y_f = cur.cy as f32;
            prev_mb = CollapsibleMarginSet::ZERO;
            has_prev_block = false;
        }
        cur.pending_space = false;
        let cleared = shelf.clear_y(cst.clear_mode).max(shelf.clear_y(cst.clear_before));
        if (cleared as f32) > cur_y_f {
            cur.cy = cleared;
            cur_y_f = cleared as f32;
            prev_mb = CollapsibleMarginSet::ZERO;
        }
        let c_tag = ctx.doc.element(cid).map(|e| e.tag.as_str()).unwrap_or("");
        let c_bfc = establishes_bfc_v2(&cst, c_tag);
        let (slot_x, slot_w) = if c_bfc && !shelf.is_empty() {
            let (bl, br) = shelf.band_at(cur.cy, 0, inner_w_u32);
            (bl as f32, br.saturating_sub(bl) as f32)
        } else {
            (0.0, inner_w_f)
        };
        let cm = resolve_margin(&cst, child_parent_w);
        let ml = cm.left.unwrap_or(0.0);
        let mr = cm.right.unwrap_or(0.0);
        let c_avail_w = if is_shrink && input.known_dimensions.width.is_none() {
            input.available_space.width.map_definite(|_| (slot_w - ml - mr).max(0.0))
        } else {
            AvailableSpace::Definite((slot_w - ml - mr).max(0.0))
        };
        let c_pb = Size {
            width: super::types::resolve_padding(&cst, child_parent_w).sum_h()
                + super::types::resolve_border(&cst).sum_h(),
            height: super::types::resolve_padding(&cst, child_parent_w).sum_v()
                + super::types::resolve_border(&cst).sum_v(),
        };
        let c_st = SolverStyle::from_v2(&cst);
        let (c_sk_raw, c_min_raw, c_max_raw) = c_st.resolve_dims(
            Size { width: child_parent_w, height: child_parent_h },
            c_pb,
        );
        let c_style_known = c_st.apply_ar(c_sk_raw, c_pb);
        let c_min = c_st.apply_ar(c_min_raw, c_pb);
        let c_max = c_st.apply_ar(c_max_raw, c_pb);
        let c_known_w = if let Some(sw) = c_style_known.width {
            Some(sw)
        } else if let AvailableSpace::Definite(aw) = c_avail_w {
            if !is_shrink && stretches_in_block(&cst, c_tag) {
                Some(apply_min_max_opt(aw, c_min.width, c_max.width).max(c_pb.width))
            } else {
                None
            }
        } else {
            None
        };
        let mut m_in = LayoutInput::measure(
            Size { width: c_known_w, height: None },
            Size { width: child_parent_w, height: child_parent_h },
            Size { width: c_avail_w, height: child_avail_h },
        );
        m_in.definite_height = c_style_known.height.is_some();
        let c_in_shelf = if c_bfc || shelf.is_empty() {
            FloatShelf::new()
        } else {
            shelf.translate_from_parent(0, cur_y_f.round() as i32)
        };
        let (m_out, m_exp) = measure_block_child(
            ctx, cid, c_in_shelf, c_bfc, m_in, c_avail_w, c_min.width, c_max.width,
            c_pb.width, is_shrink && c_known_w.is_none() && stretches_in_block(&cst, c_tag),
            depth + 1,
        );
        let c_top_m = CollapsibleMarginSet::from_margin(cm.top.unwrap_or(0.0))
            .collapse_with(m_out.top_margin);
        let c_bot_m = CollapsibleMarginSet::from_margin(cm.bottom.unwrap_or(0.0))
            .collapse_with(m_out.bottom_margin);
        let combined = if has_prev_block {
            prev_mb.collapse_with(c_top_m)
        } else {
            c_top_m
        };
        let cy_placed_f = cur_y_f + combined.resolve();
        let rem_w = (slot_w - m_out.size.width).max(0.0);
        let cx = pb_l
            + slot_x
            + match (cm.left, cm.right) {
                (None, None) => rem_w / 2.0,
                (None, Some(r)) => (rem_w - r).max(0.0),
                (Some(l), _) => l,
            };
        let cy = pb_t + cy_placed_f;
        let dx = (cx - pb_l).round() as i32;
        let dy = (cy - pb_t).round() as i32;
        if perform {
            let c_oof_start = ctx.pending_oof.len();
            let mut l_in = LayoutInput::layout(
                Size { width: Some(m_out.size.width), height: Some(m_out.size.height) },
                Size { width: child_parent_w, height: child_parent_h },
                Size { width: c_avail_w, height: child_avail_h },
            );
            l_in.definite_height = c_style_known.height.is_some();
            let c_in_shelf = if c_bfc || shelf.is_empty() {
                FloatShelf::new()
            } else {
                shelf.translate_from_parent(dx, dy)
            };
            let (_, c_exp) = call_with_float_shelf(ctx, cid, c_in_shelf, c_bfc, l_in, depth + 1);
            if !c_bfc && !c_exp.is_empty() {
                shelf.merge_shifted(&c_exp, dx, dy);
            }
            shift_pending_oof(ctx, c_oof_start, cx, cy);
            if let Some(slot) = ctx.layouts.get_mut(cid) {
                slot.location = Point { x: cx, y: cy };
                slot.cb_node = id;
            }
        } else if !c_bfc && !m_exp.is_empty() {
            shelf.merge_shifted(&m_exp, dx, dy);
        }
        if m_out.margins_can_collapse_through {
            prev_mb = combined.collapse_with(c_bot_m);
        } else {
            cur_y_f = cy_placed_f + m_out.size.height;
            cur.cy = cur_y_f.round().max(0.0) as u32;
            prev_mb = c_bot_m;
            has_prev_block = true;
        }
        cur.ix = shelf.band_at(cur.cy, 0, inner_w_u32).0;
        max_content_x = max_content_x.max(slot_x + m_out.size.width + ml + mr);
    }

    if perform && !runs_out.is_empty() {
        if let Some(slot) = ctx.layouts.get_mut(id) {
            slot.text_runs = runs_out;
        }
    }

    let flow_end = (cur_y_f
        + cur.lh as f32
        + if has_prev_block { prev_mb.resolve().max(0.0) } else { 0.0 })
        .max(0.0);
    let clear_end = if st.clear_after != ClearV2::None {
        shelf.clear_y(st.clear_after) as f32
    } else {
        0.0
    };
    let end_y = if is_bfc {
        flow_end.max(shelf.max_bottom() as f32)
    } else {
        flow_end.max(clear_end)
    };
    let final_w = input.known_dimensions.width.unwrap_or_else(|| {
        if is_fit_shrink {
            (max_content_x + pb.width).max(pb.width)
        } else if is_shrink {
            (max_content_x + pb.width).max(pb.width)
        } else {
            match input.available_space.width {
                AvailableSpace::Definite(aw) => aw.max(pb.width),
                _ => (max_content_x + pb.width).max(pb.width),
            }
        }
    });
    let final_h = input.known_dimensions.height.unwrap_or(end_y + pb.height);
    finish_shelf(ctx, is_bfc, &shelf, inherited_len, pb_l, pb_t);
    LayoutOutput {
        size: Size { width: final_w, height: final_h },
        content_size: Size { width: max_content_x + pb.width, height: end_y + pb.height },
        first_baseline_y: Some(pb_t + st.font_size as f32),
        ..LayoutOutput::default()
    }
}
