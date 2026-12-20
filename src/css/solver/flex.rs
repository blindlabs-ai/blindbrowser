//! W3C CSS Flexible Box Layout Module Level 1 (Section 9) recursive solver.

use crate::css_cascade::{AlignV2, BoxSizingV2, DisplayV2, JustifyV2, PositionV2, StyleV2};
use crate::html_dom::{NodeId, NodeKind};

use super::block::is_ws_text_node;
use super::solver_style::SolverStyle;
use super::types::{
    apply_aspect_ratio, apply_min_max_opt, is_out_of_flow, resolve_border, resolve_margin,
    resolve_padding, AvailableSpace, LayoutInput, LayoutOutput, PendingOof, Point, Rect,
    RequestedAxis, RunMode, Size, SizingMode, SolverCtx,
};
use super::{compute_layout_depth, shift_pending_oof};

struct FlexItem {
    id: NodeId,
    order: i32,
    grow: f32,
    shrink: f32,
    align_self: AlignV2,
    margin: Rect<Option<f32>>,
    pb: Size<f32>,
    spec_cross: Option<f32>,
    aspect_ratio: Option<(u32, u32)>,
    box_sizing: BoxSizingV2,
    definite_main: bool,
    auto_cross: bool,
    min_sz: Size<Option<f32>>,
    max_sz: Size<Option<f32>>,
    flex_base: f32,
    min_main: f32,
    max_main: f32,
    hyp_main: f32,
    max_content_main: f32,
    target_main: f32,
    frozen: bool,
    hyp_cross: f32,
    target_cross: f32,
    baseline_y: Option<f32>,
    offset_main: f32,
    offset_cross: f32,
}

impl FlexItem {
    #[inline]
    fn outer_main(&self, is_row: bool, use_target: bool) -> f32 {
        let (ms, me) = self.margin_main(is_row);
        let main = if use_target { self.target_main } else { self.hyp_main };
        main + ms.unwrap_or(0.0) + me.unwrap_or(0.0)
    }

    #[inline]
    fn margin_main(&self, is_row: bool) -> (Option<f32>, Option<f32>) {
        if is_row {
            (self.margin.left, self.margin.right)
        } else {
            (self.margin.top, self.margin.bottom)
        }
    }

    #[inline]
    fn margin_cross(&self, is_row: bool) -> (Option<f32>, Option<f32>) {
        if is_row {
            (self.margin.top, self.margin.bottom)
        } else {
            (self.margin.left, self.margin.right)
        }
    }
}

struct FlexLine {
    start: usize,
    end: usize,
    cross_size: f32,
    max_ascent: f32,
}

pub(crate) fn compute_flex_layout(
    ctx: &mut SolverCtx<'_>,
    id: NodeId,
    st: &StyleV2,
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
    let is_row = st.flex_dir.is_row();
    let is_rev = st.flex_dir.is_reverse();
    let main_gap = if is_row { st.col_gap as f32 } else { st.row_gap as f32 };
    let cross_gap = if is_row { st.row_gap as f32 } else { st.col_gap as f32 };

    let s_st = SolverStyle::from_v2(st);
    let (_, c_min_raw, c_max_raw) = s_st.resolve_dims(input.parent_size, pb);
    let container_min = s_st.apply_ar(c_min_raw, pb);
    let container_max = s_st.apply_ar(c_max_raw, pb);
    let max_inner_main_opt = container_max.main(is_row).map(|m| (m - pb.main(is_row)).max(0.0));
    let min_inner_main_opt = container_min.main(is_row).map(|m| (m - pb.main(is_row)).max(0.0));
    let max_inner_w_opt = container_max.width.map(|m| (m - pb.width).max(0.0));
    let min_inner_w_opt = container_min.width.map(|m| (m - pb.width).max(0.0));

    let is_shrink = st.fit_content
        || st.inline_flex
        || input.sizing_mode == SizingMode::ContentSize;
    let avail_inner_w = match input.known_dimensions.width {
        Some(w) => AvailableSpace::Definite((w - pb.width).max(0.0)),
        None => input.available_space.width.map_definite(|w| (w - pb.width).max(0.0)),
    };
    let avail_inner_h = match input.known_dimensions.height {
        Some(h) => AvailableSpace::Definite((h - pb.height).max(0.0)),
        None => input.available_space.height.map_definite(|h| (h - pb.height).max(0.0)),
    };
    let node_inner = Size {
        width: input
            .known_dimensions
            .width
            .map(|w| (w - pb.width).max(0.0))
            .or_else(|| {
                if !is_shrink {
                    avail_inner_w
                        .into_option()
                        .map(|w| apply_min_max_opt(w, min_inner_w_opt, max_inner_w_opt).max(0.0))
                } else {
                    None
                }
            }),
        height: input.known_dimensions.height.map(|h| (h - pb.height).max(0.0)),
    };
    let avail_main = if is_row { avail_inner_w } else { avail_inner_h };
    let avail_cross = if is_row { avail_inner_h } else { avail_inner_w };
    let known_main = node_inner.main(is_row);
    let known_cross = node_inner.cross(is_row);

    let children = ctx.composed_children(id);
    let mut items: Vec<FlexItem> = Vec::with_capacity(children.len());
    let mut oof_children: Vec<(NodeId, bool)> = Vec::new();

    for &cid in &children {
        let Some(node) = ctx.doc.node(cid) else { continue };
        if matches!(node.kind, NodeKind::Comment(_)) || is_ws_text_node(ctx, cid) {
            continue;
        }
        let cst = ctx.style(cid).clone();
        if cst.display == DisplayV2::None {
            continue;
        }
        if is_out_of_flow(&cst) {
            oof_children.push((cid, cst.position == PositionV2::Fixed));
            continue;
        }
        let c_pad = resolve_padding(&cst, node_inner.width);
        let c_bdr = resolve_border(&cst);
        let c_pb = Size {
            width: c_pad.sum_h() + c_bdr.sum_h(),
            height: c_pad.sum_v() + c_bdr.sum_v(),
        };
        let c_margin = resolve_margin(&cst, node_inner.width);
        let pct_parent = Size {
            width: node_inner.width,
            height: if input.definite_height { node_inner.height } else { None },
        };
        let c_st = SolverStyle::from_v2(&cst);
        let (c_sk_raw, c_min_raw, c_max_raw) = c_st.resolve_dims(pct_parent, c_pb);
        let c_sk = c_st.apply_ar(c_sk_raw, c_pb);
        let c_min_ar = c_st.apply_ar(c_min_raw, c_pb);
        let c_max_ar = c_st.apply_ar(c_max_raw, c_pb);
        let auto_cross = c_st.size.cross(is_row).is_auto();

        let align_self = cst.align_self.unwrap_or(st.align);
        let item_pb_main = c_pb.main(is_row);
        let basis_is_pct_or_calc = c_st.flex_basis.is_pct_or_calc();
        let explicit_basis = c_st.flex_basis.resolve_box(
            pct_parent.main(is_row),
            c_st.box_sizing,
            item_pb_main,
        );
        let spec_cross = if explicit_basis.is_some() {
            c_sk_raw.cross(is_row)
        } else {
            c_sk.cross(is_row)
        };

        let (mc_s, mc_e) = if is_row {
            (c_margin.top, c_margin.bottom)
        } else {
            (c_margin.left, c_margin.right)
        };
        let is_stretch_cross = align_self == AlignV2::Stretch
            && auto_cross
            && mc_s.is_some()
            && mc_e.is_some();
        let main_auto = c_sk_raw.main(is_row).is_none();
        let c_min = Size::from_axes(
            is_row,
            if main_auto { c_min_ar.main(is_row) } else { c_min_raw.main(is_row) },
            if is_stretch_cross { c_min_raw.cross(is_row) } else { c_min_ar.cross(is_row) },
        );
        let c_max = Size::from_axes(
            is_row,
            if main_auto { c_max_ar.main(is_row) } else { c_max_raw.main(is_row) },
            if is_stretch_cross { c_max_raw.cross(is_row) } else { c_max_ar.cross(is_row) },
        );
        let stretched_cross = if is_stretch_cross {
            let mc = mc_s.unwrap_or(0.0) + mc_e.unwrap_or(0.0);
            resolve_stretch_cross(known_cross, None).map(|kc| {
                apply_min_max_opt((kc - mc).max(0.0), c_min.cross(is_row), c_max.cross(is_row))
                    .max(c_pb.cross(is_row))
            })
        } else {
            None
        };
        let cross_for_basis = spec_cross.or(stretched_cross);
        let ar_main_from_stretch = if !st.flex_wrap && known_cross.is_some() {
            cst.aspect_ratio.and(stretched_cross).and_then(|dc| {
                c_st.apply_ar(Size::from_axes(is_row, None, Some(dc)), c_pb).main(is_row)
            })
        } else {
            None
        };

        let flex_base = if let Some(eb) = explicit_basis {
            eb
        } else if !basis_is_pct_or_calc && c_sk.main(is_row).is_some() {
            c_sk.main(is_row).unwrap_or(0.0)
        } else if let Some(ar_m) = ar_main_from_stretch {
            ar_m
        } else {
            let m_avail = Size::from_axes(is_row, AvailableSpace::MaxContent, avail_cross);
            let m_known = Size::from_axes(is_row, None, cross_for_basis);
            let m_in = LayoutInput {
                run_mode: RunMode::ComputeSize,
                sizing_mode: SizingMode::ContentSize,
                axis: if is_row { RequestedAxis::Horizontal } else { RequestedAxis::Vertical },
                known_dimensions: m_known,
                parent_size: pct_parent,
                available_space: m_avail,
                vertical_margins_are_collapsible: (false, false),
                definite_height: false,
            };
            compute_layout_depth(ctx, cid, m_in, depth + 1).size.main(is_row)
        };

        let min_main = if let Some(mn) = c_min_raw.main(is_row) {
            mn
        } else if cst.overflow_hidden {
            item_pb_main
        } else {
            let min_avail = Size::from_axes(is_row, AvailableSpace::MinContent, avail_cross);
            let min_in = LayoutInput {
                run_mode: RunMode::ComputeSize,
                sizing_mode: SizingMode::ContentSize,
                axis: if is_row { RequestedAxis::Horizontal } else { RequestedAxis::Vertical },
                known_dimensions: Size::from_axes(is_row, None, cross_for_basis),
                parent_size: pct_parent,
                available_space: min_avail,
                vertical_margins_are_collapsible: (false, false),
                definite_height: false,
            };
            let mc = compute_layout_depth(ctx, cid, min_in, depth + 1).size.main(is_row);
            let cap = c_sk.main(is_row).unwrap_or(f32::INFINITY);
            mc.min(cap).max(item_pb_main)
        };
        let max_main = c_max.main(is_row).unwrap_or(f32::INFINITY).max(min_main);
        let hyp_main = flex_base.min(max_main).max(min_main);
        let max_content_main = if explicit_basis.is_some()
            && cst.flex_grow_f32 > 0.0
            && known_main.is_none()
        {
            if let Some(pref) = c_sk.main(is_row) {
                pref.max(item_pb_main).min(max_main).max(min_main).max(hyp_main)
            } else {
                let m_avail = Size::from_axes(is_row, AvailableSpace::MaxContent, avail_cross);
                let m_in = LayoutInput {
                    run_mode: RunMode::ComputeSize,
                    sizing_mode: SizingMode::ContentSize,
                    axis: if is_row { RequestedAxis::Horizontal } else { RequestedAxis::Vertical },
                    known_dimensions: Size::from_axes(is_row, None, cross_for_basis),
                    parent_size: pct_parent,
                    available_space: m_avail,
                    vertical_margins_are_collapsible: (false, false),
                    definite_height: false,
                };
                let mc = compute_layout_depth(ctx, cid, m_in, depth + 1).size.main(is_row);
                mc.min(max_main).max(min_main).max(hyp_main)
            }
        } else {
            hyp_main
        };

        items.push(FlexItem {
            id: cid,
            order: cst.order,
            grow: cst.flex_grow_f32.max(0.0),
            shrink: cst.flex_shrink.max(0.0),
            align_self,
            margin: c_margin,
            pb: c_pb,
            spec_cross,
            aspect_ratio: cst.aspect_ratio,
            box_sizing: cst.box_sizing,
            definite_main: c_sk.main(is_row).is_some() || explicit_basis.is_some(),
            auto_cross,
            min_sz: c_min,
            max_sz: c_max,
            flex_base,
            min_main,
            max_main,
            hyp_main,
            max_content_main,
            target_main: hyp_main,
            frozen: false,
            hyp_cross: 0.0,
            target_cross: 0.0,
            baseline_y: None,
            offset_main: 0.0,
            offset_cross: 0.0,
        });
    }

    if input.run_mode == RunMode::PerformLayout {
        for (oof_id, is_fixed) in oof_children {
            ctx.pending_oof.push(PendingOof {
                node_id: oof_id,
                static_pos: Point { x: pb_l, y: pb_t },
                is_fixed,
            });
        }
    }

    crate::util_sort::sort_stable_by_key(&mut items, |it| it.order);

    let wrap_limit = if st.flex_wrap {
        known_main.or_else(|| match avail_main {
            AvailableSpace::Definite(av) => {
                Some(apply_min_max_opt(av, min_inner_main_opt, max_inner_main_opt).max(0.0))
            }
            AvailableSpace::MinContent => Some(min_inner_main_opt.unwrap_or(0.0)),
            AvailableSpace::MaxContent => max_inner_main_opt,
        })
    } else {
        None
    };

    let mut lines: Vec<FlexLine> = Vec::new();
    if !items.is_empty() {
        let mut line_start = 0usize;
        let mut line_sum = 0.0f32;
        for i in 0..items.len() {
            let outer_h = items[i].outer_main(is_row, false);
            let gap = if i > line_start { main_gap } else { 0.0 };
            if let Some(lim) = wrap_limit {
                if i > line_start && line_sum + gap + outer_h > lim + 0.01 {
                    lines.push(FlexLine { start: line_start, end: i, cross_size: 0.0, max_ascent: 0.0 });
                    line_start = i;
                    line_sum = outer_h;
                    continue;
                }
            }
            line_sum += gap + outer_h;
        }
        lines.push(FlexLine { start: line_start, end: items.len(), cross_size: 0.0, max_ascent: 0.0 });
    }

    let container_inner_main = known_main.unwrap_or_else(|| {
        let mut max_line_w = 0.0f32;
        let mut min_line_w = 0.0f32;
        for ln in &lines {
            let cnt = (ln.end - ln.start).saturating_sub(1) as f32;
            let sum: f32 = items[ln.start..ln.end]
                .iter()
                .map(|it| {
                    let (ms, me) = it.margin_main(is_row);
                    it.max_content_main + ms.unwrap_or(0.0) + me.unwrap_or(0.0)
                })
                .sum();
            let min_sum: f32 = items[ln.start..ln.end]
                .iter()
                .map(|it| {
                    let (ms, me) = it.margin_main(is_row);
                    let item_min = if st.flex_wrap {
                        it.flex_base.max(it.min_main).max(it.pb.main(is_row))
                    } else if it.definite_main {
                        it.hyp_main.max(it.min_main).max(it.pb.main(is_row))
                    } else {
                        it.min_main
                    };
                    item_min + ms.unwrap_or(0.0) + me.unwrap_or(0.0)
                })
                .sum();
            max_line_w = max_line_w.max(sum + cnt * main_gap);
            min_line_w = min_line_w.max(min_sum + cnt * main_gap);
        }
        let raw = if is_shrink {
            match avail_main {
                AvailableSpace::MinContent => min_line_w,
                AvailableSpace::MaxContent => max_line_w,
                AvailableSpace::Definite(av) => max_line_w.min(av).max(min_line_w),
            }
        } else {
            match avail_main {
                AvailableSpace::MinContent => min_line_w,
                AvailableSpace::MaxContent => max_line_w,
                AvailableSpace::Definite(av) => if is_row { av } else { max_line_w },
            }
        };
        apply_min_max_opt(raw, min_inner_main_opt, max_inner_main_opt).max(0.0)
    });

    for ln in &lines {
        resolve_flexible_lengths(&mut items[ln.start..ln.end], container_inner_main, main_gap, is_row);
    }

    let pct_parent = Size {
        width: node_inner.width,
        height: if input.definite_height { node_inner.height } else { None },
    };
    for it in &mut items {
        let known_c = if let Some(sc) = it.spec_cross {
            Some(
                apply_min_max_opt(sc, it.min_sz.cross(is_row), it.max_sz.cross(is_row))
                    .max(it.pb.cross(is_row)),
            )
        } else if it.aspect_ratio.is_some()
            && it.definite_main
            && input.sizing_mode == SizingMode::InherentSize
        {
            apply_aspect_ratio(
                Size::from_axes(is_row, Some(it.target_main), None),
                it.aspect_ratio,
                it.box_sizing,
                it.pb,
            )
            .cross(is_row)
            .map(|c| {
                apply_min_max_opt(c, it.min_sz.cross(is_row), it.max_sz.cross(is_row))
                    .max(it.pb.cross(is_row))
            })
        } else {
            None
        };
        let item_known = Size::from_axes(is_row, Some(it.target_main), known_c);
        let item_avail = Size::from_axes(
            is_row,
            AvailableSpace::Definite(it.target_main),
            avail_cross,
        );
        let (sizing_mode, axis) = if known_c.is_none() {
            (
                SizingMode::ContentSize,
                if is_row { RequestedAxis::Vertical } else { RequestedAxis::Horizontal },
            )
        } else {
            (SizingMode::InherentSize, RequestedAxis::Both)
        };
        let m_in = LayoutInput {
            run_mode: RunMode::ComputeSize,
            sizing_mode,
            axis,
            known_dimensions: item_known,
            parent_size: pct_parent,
            available_space: item_avail,
            vertical_margins_are_collapsible: (false, false),
            definite_height: false,
        };
        let out = compute_layout_depth(ctx, it.id, m_in, depth + 1);
        it.hyp_cross = known_c.unwrap_or_else(|| {
            apply_min_max_opt(
                out.size.cross(is_row),
                it.min_sz.cross(is_row),
                it.max_sz.cross(is_row),
            )
            .max(it.pb.cross(is_row))
        });
        it.target_cross = it.hyp_cross;
        it.baseline_y = out.first_baseline_y;
    }

    for ln in &mut lines {
        let mut max_c = 0.0f32;
        let mut max_asc = f32::NEG_INFINITY;
        let mut max_desc = f32::NEG_INFINITY;
        for it in &items[ln.start..ln.end] {
            let (mc_s, mc_e) = it.margin_cross(is_row);
            let m_s = mc_s.unwrap_or(0.0);
            let m_e = mc_e.unwrap_or(0.0);
            if it.align_self == AlignV2::Baseline
                && is_row
                && mc_s.is_some()
                && mc_e.is_some()
            {
                let b = it.baseline_y.unwrap_or(it.hyp_cross);
                max_asc = max_asc.max(m_s + b);
                max_desc = max_desc.max(it.hyp_cross - b + m_e);
            } else {
                max_c = max_c.max(it.hyp_cross + m_s + m_e);
            }
        }
        if max_asc.is_finite() && max_desc.is_finite() {
            max_c = max_c.max(max_asc + max_desc);
            ln.max_ascent = max_asc;
        } else {
            ln.max_ascent = 0.0;
        }
        ln.cross_size = max_c.max(0.0);
    }

    let total_lines_cross: f32 = lines.iter().map(|l| l.cross_size).sum::<f32>()
        + (lines.len().saturating_sub(1) as f32) * cross_gap;
    let container_inner_cross = known_cross.unwrap_or_else(|| {
        let min_c = container_min.cross(is_row).map(|m| (m - pb.cross(is_row)).max(0.0));
        let max_c = container_max.cross(is_row).map(|m| (m - pb.cross(is_row)).max(0.0));
        apply_min_max_opt(total_lines_cross, min_c, max_c).max(0.0)
    });

    if !st.flex_wrap && lines.len() == 1 {
        lines[0].cross_size = container_inner_cross;
    } else if !lines.is_empty() && container_inner_cross > total_lines_cross {
        let extra_cross = (container_inner_cross - total_lines_cross) / lines.len() as f32;
        for ln in &mut lines {
            ln.cross_size += extra_cross;
        }
    }

    for ln in &lines {
        let mut free_main = container_inner_main
            - (ln.end - ln.start).saturating_sub(1) as f32 * main_gap
            - items[ln.start..ln.end].iter().map(|it| it.outer_main(is_row, true)).sum::<f32>();

        let auto_cnt: usize = items[ln.start..ln.end]
            .iter()
            .map(|it| {
                let (ms, me) = it.margin_main(is_row);
                usize::from(ms.is_none()) + usize::from(me.is_none())
            })
            .sum();
        let auto_each = if free_main > 0.0 && auto_cnt > 0 {
            let v = free_main / auto_cnt as f32;
            free_main = 0.0;
            v
        } else {
            0.0
        };

        let cnt = (ln.end - ln.start) as f32;
        let (start_off, between_gap) = match st.justify {
            JustifyV2::Start => (0.0, main_gap),
            JustifyV2::End => (free_main, main_gap),
            JustifyV2::Center => (free_main / 2.0, main_gap),
            JustifyV2::SpaceBetween => {
                if ln.end - ln.start > 1 && free_main > 0.0 {
                    (0.0, main_gap + free_main / (cnt - 1.0))
                } else {
                    (if free_main <= 0.0 && is_rev { free_main } else { 0.0 }, main_gap)
                }
            }
            JustifyV2::SpaceAround => {
                if free_main > 0.0 && cnt > 0.0 {
                    let s = free_main / cnt;
                    (s / 2.0, main_gap + s)
                } else if free_main > 0.0 {
                    (free_main / 2.0, main_gap)
                } else {
                    (if is_rev { free_main } else { 0.0 }, main_gap)
                }
            }
            JustifyV2::SpaceEvenly => {
                if free_main > 0.0 && cnt > 0.0 {
                    let s = free_main / (cnt + 1.0);
                    (s, main_gap + s)
                } else if free_main > 0.0 {
                    (free_main / 2.0, main_gap)
                } else {
                    (if is_rev { free_main } else { 0.0 }, main_gap)
                }
            }
        };

        if !is_rev {
            let mut cursor = start_off;
            for it in &mut items[ln.start..ln.end] {
                let (ms, me) = it.margin_main(is_row);
                let ml = ms.unwrap_or(auto_each);
                let mr = me.unwrap_or(auto_each);
                it.offset_main = cursor + ml;
                cursor += ml + it.target_main + mr + between_gap;
            }
        } else {
            let mut cursor = container_inner_main - start_off;
            for it in &mut items[ln.start..ln.end] {
                let (ms, me) = it.margin_main(is_row);
                let ml = ms.unwrap_or(auto_each);
                let mr = me.unwrap_or(auto_each);
                cursor -= mr + it.target_main;
                it.offset_main = cursor;
                cursor -= ml + between_gap;
            }
        }
    }

    if st.flex_wrap && st.flex_wrap_reverse {
        let mut cross_cursor = container_inner_cross;
        for ln in &lines {
            cross_cursor -= ln.cross_size;
            place_flex_line_items(&mut items[ln.start..ln.end], ln, cross_cursor, is_row, true);
            cross_cursor -= cross_gap;
        }
    } else {
        let mut cross_cursor = 0.0f32;
        for ln in &lines {
            place_flex_line_items(&mut items[ln.start..ln.end], ln, cross_cursor, is_row, false);
            cross_cursor += ln.cross_size + cross_gap;
        }
    }

    if input.run_mode == RunMode::PerformLayout {
        let parent_sz = Size {
            width: Some(if is_row { container_inner_main } else { container_inner_cross }),
            height: if is_row {
                if input.definite_height { Some(container_inner_cross) } else { None }
            } else if input.definite_height {
                Some(container_inner_main)
            } else {
                None
            },
        };
        for it in &items {
            let (x, y) = if is_row {
                (pb_l + it.offset_main, pb_t + it.offset_cross)
            } else {
                (pb_l + it.offset_cross, pb_t + it.offset_main)
            };
            let item_sz = Size::from_axes(is_row, it.target_main, it.target_cross);
            let c_oof_start = ctx.pending_oof.len();
            let def_h = if is_row {
                it.spec_cross.is_some()
                    || it.aspect_ratio.is_some()
                    || (it.align_self == AlignV2::Stretch
                        && it.auto_cross
                        && it.margin.top.is_some()
                        && it.margin.bottom.is_some())
            } else {
                it.definite_main || (input.definite_height && known_main.is_some())
            };
            let l_in = LayoutInput {
                run_mode: RunMode::PerformLayout,
                sizing_mode: SizingMode::InherentSize,
                axis: RequestedAxis::Both,
                known_dimensions: Size { width: Some(item_sz.width), height: Some(item_sz.height) },
                parent_size: parent_sz,
                available_space: Size {
                    width: AvailableSpace::Definite(item_sz.width),
                    height: AvailableSpace::Definite(item_sz.height),
                },
                vertical_margins_are_collapsible: (false, false),
                definite_height: def_h,
            };
            let _ = compute_layout_depth(ctx, it.id, l_in, depth + 1);
            shift_pending_oof(ctx, c_oof_start, x, y);
            if let Some(slot) = ctx.layouts.get_mut(it.id) {
                slot.location = Point { x, y };
                slot.cb_node = id;
            }
        }
    }

    let final_inner = Size::from_axes(is_row, container_inner_main, container_inner_cross);
    let final_outer = Size {
        width: input.known_dimensions.width.unwrap_or(final_inner.width + pb.width),
        height: input.known_dimensions.height.unwrap_or(final_inner.height + pb.height),
    };
    let first_baseline_y = items.first().and_then(|it| {
        let rel = if is_row { it.offset_cross } else { it.offset_main };
        it.baseline_y.map(|b| pb_t + rel + b)
    });
    LayoutOutput {
        size: final_outer,
        content_size: final_outer,
        first_baseline_y,
        ..LayoutOutput::default()
    }
}

#[inline]
fn resolve_stretch_cross(known_cross: Option<f32>, line_cross: Option<f32>) -> Option<f32> {
    known_cross.or(line_cross)
}

fn place_flex_line_items(
    line_items: &mut [FlexItem],
    ln: &FlexLine,
    cross_cursor: f32,
    is_row: bool,
    rev_c: bool,
) {
    for it in line_items {
        let (mc_s, mc_e) = it.margin_cross(is_row);
        let m_s = mc_s.unwrap_or(0.0);
        let m_e = mc_e.unwrap_or(0.0);
        if it.align_self == AlignV2::Stretch
            && it.auto_cross
            && mc_s.is_some()
            && mc_e.is_some()
        {
            if let Some(lc) = resolve_stretch_cross(None, Some(ln.cross_size)) {
                let stretched = (lc - m_s - m_e).max(it.pb.cross(is_row));
                it.target_cross = apply_min_max_opt(
                    stretched,
                    it.min_sz.cross(is_row),
                    it.max_sz.cross(is_row),
                );
            }
        }
        let free_c = ln.cross_size - it.target_cross - m_s - m_e;
        let rel_c = match (mc_s, mc_e) {
            (None, None) => free_c / 2.0,
            (None, Some(_)) => free_c,
            (Some(_), None) => 0.0,
            (Some(_), Some(_)) => match it.align_self {
                AlignV2::Start | AlignV2::Stretch => if rev_c { free_c } else { 0.0 },
                AlignV2::Center => free_c / 2.0,
                AlignV2::End => if rev_c { 0.0 } else { free_c },
                AlignV2::Baseline if is_row => {
                    if rev_c {
                        free_c
                    } else {
                        let asc = m_s + it.baseline_y.unwrap_or(it.target_cross);
                        (ln.max_ascent - asc).max(0.0)
                    }
                }
                AlignV2::Baseline => if rev_c { free_c } else { 0.0 },
            },
        };
        it.offset_cross = cross_cursor + m_s + rel_c;
    }
}

fn resolve_flexible_lengths(
    line: &mut [FlexItem],
    target_main: f32,
    main_gap: f32,
    is_row: bool,
) {
    let gaps = line.len().saturating_sub(1) as f32 * main_gap;
    let hyp_sum: f32 = line.iter().map(|it| it.outer_main(is_row, false)).sum();
    let growing = hyp_sum + gaps < target_main;

    let mut initial_free = target_main - gaps;
    for it in line.iter_mut() {
        let (ms, me) = it.margin_main(is_row);
        let m_sum = ms.unwrap_or(0.0) + me.unwrap_or(0.0);
        let factor = if growing { it.grow } else { it.shrink };
        let inflexible = factor == 0.0
            || (growing && it.flex_base > it.hyp_main)
            || (!growing && it.flex_base < it.hyp_main);
        it.frozen = inflexible;
        if inflexible {
            it.target_main = it.hyp_main;
            initial_free -= it.hyp_main + m_sum;
        } else {
            it.target_main = it.flex_base;
            initial_free -= it.flex_base + m_sum;
        }
    }

    for _ in 0..=line.len() {
        let mut unfrozen_cnt = 0usize;
        let mut rem_free = target_main - gaps;
        let mut sum_factors = 0.0f32;
        let mut sum_scaled_shrink = 0.0f32;

        for it in line.iter() {
            let (ms, me) = it.margin_main(is_row);
            let m_sum = ms.unwrap_or(0.0) + me.unwrap_or(0.0);
            if it.frozen {
                rem_free -= it.target_main + m_sum;
            } else {
                unfrozen_cnt += 1;
                rem_free -= it.flex_base + m_sum;
                sum_factors += if growing { it.grow } else { it.shrink };
                sum_scaled_shrink += it.shrink * it.flex_base;
            }
        }
        if unfrozen_cnt == 0 {
            break;
        }
        if sum_factors < 1.0 {
            let scaled = initial_free * sum_factors;
            if scaled.abs() < rem_free.abs() {
                rem_free = scaled;
            }
        }
        if sum_factors > 0.0 && rem_free.abs() > 0.001 {
            for it in line.iter_mut() {
                if it.frozen {
                    continue;
                }
                if growing {
                    if rem_free > 0.0 {
                        it.target_main = it.flex_base + rem_free * (it.grow / sum_factors);
                    } else {
                        it.target_main = it.flex_base;
                    }
                } else if rem_free < 0.0 && sum_scaled_shrink > 0.0 {
                    let ratio = (it.shrink * it.flex_base) / sum_scaled_shrink;
                    it.target_main = it.flex_base + rem_free * ratio;
                } else {
                    it.target_main = it.flex_base;
                }
            }
        }

        let mut total_violation = 0.0f32;
        let mut violations = vec![0.0f32; line.len()];
        for (i, it) in line.iter_mut().enumerate() {
            if it.frozen {
                continue;
            }
            let clamped = it.target_main.min(it.max_main).max(it.min_main);
            let v = clamped - it.target_main;
            it.target_main = clamped;
            violations[i] = v;
            total_violation += v;
        }
        if total_violation.abs() < 0.01 {
            for it in line.iter_mut() {
                it.frozen = true;
            }
            break;
        }
        for (i, it) in line.iter_mut().enumerate() {
            if !it.frozen
                && ((total_violation > 0.0 && violations[i] > 0.0)
                    || (total_violation < 0.0 && violations[i] < 0.0))
            {
                it.frozen = true;
            }
        }
    }
}
