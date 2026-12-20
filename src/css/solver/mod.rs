//! Direct 1:1 W3C recursive constraint layout solver with memoized sizing cache.

pub mod block;
pub mod flex;
pub mod grid;
pub mod grid_tracks;
pub mod solver_style;
pub mod table;
pub mod types;

use crate::css_cascade::{BoxSizingV2, DisplayV2, StyleV2};
use crate::css_selectors::MediaEnv;
use crate::html_dom::{Document, NodeId, NodeKind};

use solver_style::{Dim, SolverStyle};
use types::{
    apply_aspect_ratio, apply_min_max_opt, clamp_opt_size, establishes_abs_cb,
    measure_replaced_with_ratio, measure_text_box, quantize_key, resolve_border, resolve_inset,
    resolve_margin, resolve_padding, resolve_replaced_auto_size, resolve_style_dims,
    AvailableSpace, LayoutInput, LayoutOutput, NodeLayout, PendingOof, Point, Rect, RunMode, Size,
    SizingMode, SolverCtx,
};

const MAX_SOLVER_DEPTH: usize = 64;
const MAX_CACHE_PER_NODE: usize = 16;

pub(crate) fn solve_document_layout(
    doc: &Document,
    styles: &[StyleV2],
    env: &MediaEnv,
) -> Vec<NodeLayout> {
    let n = doc.nodes.len();
    let mut ctx = SolverCtx {
        doc,
        styles,
        env,
        layouts: vec![NodeLayout::default(); n],
        children_cache: vec![None; n],
        measure_cache: vec![Vec::new(); n],
        pending_oof: Vec::new(),
        float_shelf: crate::css::float_shelf::FloatShelf::new(),
        float_export: Vec::new(),
    };
    let vp_w = env.viewport_w as f32;
    let vp_h = env.viewport_h as f32;
    let root_input = LayoutInput {
        run_mode: RunMode::PerformLayout,
        sizing_mode: SizingMode::InherentSize,
        axis: types::RequestedAxis::Both,
        known_dimensions: Size { width: Some(vp_w), height: None },
        parent_size: Size { width: Some(vp_w), height: Some(vp_h) },
        available_space: Size {
            width: AvailableSpace::Definite(vp_w),
            height: AvailableSpace::MaxContent,
        },
        vertical_margins_are_collapsible: (false, false),
        definite_height: false,
    };
    let _ = compute_layout_depth(&mut ctx, doc.root, root_input, 0);
    ctx.layouts
}

#[inline]
fn cache_key(input: &LayoutInput) -> u64 {
    let v_bits = (u64::from(input.vertical_margins_are_collapsible.0) << 62)
        | (u64::from(input.vertical_margins_are_collapsible.1) << 63);
    quantize_key(input) ^ v_bits
}

pub(crate) fn compute_layout_depth(
    ctx: &mut SolverCtx<'_>,
    id: NodeId,
    input: LayoutInput,
    depth: usize,
) -> LayoutOutput {
    if depth > MAX_SOLVER_DEPTH {
        return LayoutOutput::default();
    }
    let Some(node_kind) = ctx.doc.node(id).map(|n| &n.kind) else {
        return LayoutOutput::default();
    };
    if matches!(node_kind, NodeKind::Comment(_)) {
        return LayoutOutput::default();
    }
    let st = ctx.style(id).clone();
    if st.display == DisplayV2::None {
        return LayoutOutput::default();
    }

    let incoming_empty = ctx.float_shelf.is_empty();
    ctx.float_export.clear();
    let key = cache_key(&input);
    if incoming_empty && input.run_mode == RunMode::ComputeSize {
        if let Some(entries) = ctx.measure_cache.get(id) {
            if let Some((_, cached)) = entries.iter().find(|(k, _)| *k == key) {
                return *cached;
            }
        }
    }

    let is_doc = matches!(node_kind, NodeKind::Document);
    let tag = match node_kind {
        NodeKind::Element(el) => el.tag.as_str(),
        _ => "",
    };

    let (padding, border, margin) = if is_doc {
        (Rect::ZERO, Rect::ZERO, Rect { top: Some(0.0), right: Some(0.0), bottom: Some(0.0), left: Some(0.0) })
    } else {
        (
            resolve_padding(&st, input.parent_size.width),
            resolve_border(&st),
            resolve_margin(&st, input.parent_size.width),
        )
    };
    let pb = Size { width: padding.sum_h() + border.sum_h(), height: padding.sum_v() + border.sum_v() };

    let s_st = SolverStyle::from_v2(&st);
    let (raw_sk, raw_min, raw_max) = if is_doc {
        (
            Size { width: None, height: None },
            Size { width: None, height: None },
            Size { width: None, height: None },
        )
    } else {
        s_st.resolve_dims(input.parent_size, pb)
    };
    let (style_known, raw_min_scoped, raw_max_scoped) = if input.sizing_mode == SizingMode::ContentSize {
        match input.axis {
            types::RequestedAxis::Horizontal => (
                Size { width: None, height: raw_sk.height },
                Size { width: None, height: raw_min.height },
                Size { width: None, height: raw_max.height },
            ),
            types::RequestedAxis::Vertical => (
                Size { width: raw_sk.width, height: None },
                Size { width: raw_min.width, height: None },
                Size { width: raw_max.width, height: None },
            ),
            types::RequestedAxis::Both => (
                Size { width: None, height: None },
                Size { width: None, height: None },
                Size { width: None, height: None },
            ),
        }
    } else {
        (raw_sk, raw_min, raw_max)
    };
    let both_known = input.known_dimensions.width.is_some() && input.known_dimensions.height.is_some();
    let (min_sz, max_sz) = if both_known {
        (raw_min_scoped, raw_max_scoped)
    } else {
        (s_st.apply_ar(raw_min_scoped, pb), s_st.apply_ar(raw_max_scoped, pb))
    };

    let mut known = Size {
        width: input.known_dimensions.width.or(style_known.width),
        height: input.known_dimensions.height.or(style_known.height),
    };
    known = Size {
        width: known.width.map(|w| apply_min_max_opt(w, min_sz.width, max_sz.width).max(pb.width)),
        height: known.height.map(|h| apply_min_max_opt(h, min_sz.height, max_sz.height).max(pb.height)),
    };
    if input.sizing_mode == SizingMode::InherentSize {
        known = s_st.apply_ar(known, pb);
    }
    known = Size {
        width: known.width.map(|w| apply_min_max_opt(w, min_sz.width, max_sz.width).max(pb.width)),
        height: known.height.map(|h| apply_min_max_opt(h, min_sz.height, max_sz.height).max(pb.height)),
    };

    if let NodeKind::Text(txt) = node_kind {
        let mut sz = measure_text_box(txt, &st, input.available_space.width);
        sz.width = known.width.unwrap_or(sz.width);
        sz.height = known.height.unwrap_or(sz.height);
        sz = clamp_opt_size(sz, min_sz, max_sz);
        if input.run_mode == RunMode::PerformLayout {
            if let Some(slot) = ctx.layouts.get_mut(id) {
                slot.size = sz;
                slot.content_size = sz;
                slot.padding = Rect::ZERO;
                slot.border = Rect::ZERO;
                slot.margin = Rect::ZERO;
                slot.first_baseline_y = Some(st.font_size as f32);
                slot.placed = true;
                slot.text_runs.clear();
                if !txt.trim().is_empty() || st.preserve_newlines {
                    slot.text_runs.push(types::SolvedTextRun {
                        node_id: id,
                        x: 0.0,
                        y: 0.0,
                        max_w: sz.width.max(1.0),
                        text: txt.trim().to_string(),
                    });
                }
            }
        }
        let out = LayoutOutput {
            size: sz,
            content_size: sz,
            first_baseline_y: Some(st.font_size as f32),
            ..LayoutOutput::default()
        };
        store_cache(ctx, id, input.run_mode, key, out);
        return out;
    }

    if let Some(rep_m) = (!is_doc)
        .then(|| measure_replaced_with_ratio(ctx, id, tag, &st, input.available_space.width))
        .flatten()
    {
        let rep = rep_m.size;
        let rep_box_w = if st.box_sizing == BoxSizingV2::ContentBox {
            rep.width + pb.width
        } else {
            rep.width
        };
        let rep_box_h = if st.box_sizing == BoxSizingV2::ContentBox {
            rep.height + pb.height
        } else {
            rep.height
        };
        let nat_ar = rep_m.aspect_ratio.filter(|_| st.aspect_ratio.is_none());
        let mut sz = match (known.width, known.height, nat_ar) {
            (Some(kw), Some(kh), _) => Size { width: kw, height: kh },
            (None, Some(kh), Some((aw, ah))) => {
                let ch = (kh - pb.height).max(0.0);
                let cw = if ch > 0.0 { ch * (aw / ah) } else { 0.0 };
                let w = apply_min_max_opt(cw + pb.width, min_sz.width, max_sz.width).max(pb.width);
                Size { width: w, height: kh }
            }
            (Some(kw), None, Some((aw, ah))) => {
                let cw = (kw - pb.width).max(0.0);
                let ch = if cw > 0.0 { cw * (ah / aw) } else { 0.0 };
                let h = apply_min_max_opt(ch + pb.height, min_sz.height, max_sz.height).max(pb.height);
                Size { width: kw, height: h }
            }
            (None, None, Some((aw, ah))) => {
                let sub = |opt: Option<f32>, d: f32| opt.map(|v| (v - d).max(0.0));
                let min_c = Size { width: sub(min_sz.width, pb.width), height: sub(min_sz.height, pb.height) };
                let max_c = Size { width: sub(max_sz.width, pb.width), height: sub(max_sz.height, pb.height) };
                let auto_c = resolve_replaced_auto_size(aw, ah, min_c, max_c);
                Size { width: auto_c.width + pb.width, height: auto_c.height + pb.height }
            }
            _ => {
                let inferred_img_w = if tag == "img"
                    && known.width.is_none()
                    && st.aspect_ratio.is_none()
                    && ctx.doc.get_attr(id, "width").is_none()
                {
                    known.height.map(|kh| {
                        let ch = (kh - pb.height).max(0.0);
                        ((ch * 2.0).min(300.0) + pb.width).max(pb.width)
                    })
                } else {
                    None
                };
                Size {
                    width: known.width.or(inferred_img_w).unwrap_or(rep_box_w.max(pb.width)),
                    height: known.height.unwrap_or(rep_box_h.max(pb.height)),
                }
            }
        };
        if input.sizing_mode == SizingMode::InherentSize {
            sz = clamp_opt_size(sz, min_sz, max_sz);
        } else if input.axis == types::RequestedAxis::Horizontal
            && matches!(input.available_space.width, AvailableSpace::MinContent)
            && known.width.is_none()
            && (s_st.size.width.is_pct_or_calc() || s_st.max_size.width.is_pct_or_calc())
        {
            // CSS Sizing 3 / Flexbox 1 Sec. 4.5: replaced elements with cyclic
            // percentage width or max-width may shrink to their min-width floor.
            sz.width = raw_min.width.unwrap_or(pb.width).max(pb.width);
        }
        if input.run_mode == RunMode::PerformLayout {
            store_node_layout(ctx, id, sz, sz, padding, border, margin, None);
        }
        let out = LayoutOutput { size: sz, content_size: sz, ..LayoutOutput::default() };
        store_cache(ctx, id, input.run_mode, key, out);
        return out;
    }

    if input.run_mode == RunMode::PerformLayout {
        if let Some(slot) = ctx.layouts.get_mut(id) {
            slot.text_runs.clear();
        }
    }

    let oof_start = ctx.pending_oof.len();
    let container_input = LayoutInput {
        known_dimensions: known,
        definite_height: input.definite_height
            || style_known.height.is_some()
            || (st.aspect_ratio.is_some() && known.height.is_some()),
        ..input
    };
    let mut out = match st.display {
        DisplayV2::Flex => {
            flex::compute_flex_layout(ctx, id, &st, container_input, padding, border, depth)
        }
        DisplayV2::Grid => {
            grid::compute_grid_layout(ctx, id, &st, container_input, padding, border, depth)
        }
        DisplayV2::Table | DisplayV2::InlineTable => {
            table::compute_table_layout(ctx, id, &st, container_input, padding, border, depth)
        }
        DisplayV2::Block | DisplayV2::InlineBlock
            if table::has_table_internal_child(ctx, id) =>
        {
            table::compute_table_layout(ctx, id, &st, container_input, padding, border, depth)
        }
        _ => block::compute_block_layout(
            ctx,
            id,
            &st,
            tag,
            is_doc,
            container_input,
            padding,
            border,
            min_sz,
            max_sz,
            depth,
        ),
    };

    if input.sizing_mode == SizingMode::InherentSize {
        out.size.width = known.width.unwrap_or(out.size.width);
        out.size.height = known.height.unwrap_or(out.size.height);
        out.size = clamp_opt_size(out.size, min_sz, max_sz);
        out.size.width = out.size.width.max(pb.width);
        out.size.height = out.size.height.max(pb.height);
        let can_transfer_ar = known.width.is_some()
            || known.height.is_some()
            || min_sz.width.is_some()
            || min_sz.height.is_some()
            || (s_st.size.width == Dim::FitContent
                && matches!(st.display, DisplayV2::Block | DisplayV2::InlineBlock));
        if st.aspect_ratio.is_some()
            && can_transfer_ar
            && (known.width.is_none() || known.height.is_none())
        {
            let inferred = apply_aspect_ratio(
                Size {
                    width: known.width.or(if known.height.is_some() { None } else { Some(out.size.width) }),
                    height: known.height,
                },
                st.aspect_ratio,
                st.box_sizing,
                pb,
            );
            if let Some(h) = inferred.height {
                let clamped_h = apply_min_max_opt(h, min_sz.height, max_sz.height).max(pb.height);
                out.size.height = if known.width.is_some() {
                    clamped_h
                } else {
                    clamped_h.max(out.size.height)
                };
            }
            if let Some(w) = inferred.width {
                out.size.width = apply_min_max_opt(w, min_sz.width, max_sz.width).max(pb.width);
            }
        }
    }

    if input.run_mode == RunMode::PerformLayout {
        let mut nl = NodeLayout {
            cb_node: 0,
            location: Point::default(),
            size: out.size,
            content_size: out.content_size,
            padding,
            border,
            margin: Rect {
                top: margin.top.unwrap_or(0.0),
                right: margin.right.unwrap_or(0.0),
                bottom: margin.bottom.unwrap_or(0.0),
                left: margin.left.unwrap_or(0.0),
            },
            first_baseline_y: out.first_baseline_y,
            text_runs: Vec::new(),
            placed: true,
        };
        if let Some(slot) = ctx.layouts.get_mut(id) {
            nl.cb_node = slot.cb_node;
            nl.location = slot.location;
            nl.text_runs = core::mem::take(&mut slot.text_runs);
            *slot = nl;
        }
        resolve_captured_oof(ctx, id, &st, tag, is_doc, (out.size, border), oof_start, depth);
    } else {
        ctx.pending_oof.truncate(oof_start);
        if incoming_empty && ctx.float_export.is_empty() {
            store_cache(ctx, id, input.run_mode, key, out);
        }
    }

    out
}

#[inline]
fn store_cache(
    ctx: &mut SolverCtx<'_>,
    id: NodeId,
    mode: RunMode,
    key: u64,
    out: LayoutOutput,
) {
    if mode != RunMode::ComputeSize {
        return;
    }
    if let Some(entries) = ctx.measure_cache.get_mut(id) {
        if entries.len() >= MAX_CACHE_PER_NODE {
            entries.remove(0);
        }
        entries.push((key, out));
    }
}

fn store_node_layout(
    ctx: &mut SolverCtx<'_>,
    id: NodeId,
    size: Size<f32>,
    content_size: Size<f32>,
    padding: Rect<f32>,
    border: Rect<f32>,
    margin: Rect<Option<f32>>,
    baseline: Option<f32>,
) {
    if let Some(slot) = ctx.layouts.get_mut(id) {
        slot.size = size;
        slot.content_size = content_size;
        slot.padding = padding;
        slot.border = border;
        slot.margin = Rect {
            top: margin.top.unwrap_or(0.0),
            right: margin.right.unwrap_or(0.0),
            bottom: margin.bottom.unwrap_or(0.0),
            left: margin.left.unwrap_or(0.0),
        };
        slot.first_baseline_y = baseline;
        slot.placed = true;
    }
}

pub(crate) fn shift_pending_oof(
    ctx: &mut SolverCtx<'_>,
    oof_start: usize,
    dx: f32,
    dy: f32,
) {
    for oof in ctx.pending_oof.iter_mut().skip(oof_start) {
        oof.static_pos.x += dx;
        oof.static_pos.y += dy;
    }
}

fn resolve_captured_oof(
    ctx: &mut SolverCtx<'_>,
    cb_id: NodeId,
    cb_st: &StyleV2,
    tag: &str,
    is_doc: bool,
    cb_box: (Size<f32>, Rect<f32>),
    oof_start: usize,
    depth: usize,
) {
    let (cb_outer, cb_border) = cb_box;
    let captures_abs = is_doc || establishes_abs_cb(cb_st, tag);
    let captures_fixed = is_doc || cb_st.has_transform;
    if !captures_abs && !captures_fixed {
        return;
    }
    let vp_w = ctx.env.viewport_w as f32;
    let vp_h = ctx.env.viewport_h as f32;
    let scroll_y = ctx.env.scroll_y as f32;

    loop {
        let mut captured = Vec::new();
        let mut keep = Vec::new();
        for item in ctx.pending_oof.drain(oof_start..) {
            let take = if item.is_fixed { captures_fixed } else { captures_abs };
            if take {
                captured.push(item);
            } else {
                keep.push(item);
            }
        }
        ctx.pending_oof.extend(keep);
        if captured.is_empty() {
            break;
        }

        for oof in captured {
            let cb_rect = if is_doc {
                let y0 = if oof.is_fixed { scroll_y } else { 0.0 };
                (0.0, y0, vp_w, vp_h)
            } else {
                (
                    cb_border.left,
                    cb_border.top,
                    (cb_outer.width - cb_border.sum_h()).max(0.0),
                    (cb_outer.height - cb_border.sum_v()).max(0.0),
                )
            };
            layout_oof_child(ctx, cb_id, oof, cb_rect, depth + 1);
        }
    }
}

fn layout_oof_child(
    ctx: &mut SolverCtx<'_>,
    cb_id: NodeId,
    oof: PendingOof,
    cb_rect: (f32, f32, f32, f32),
    depth: usize,
) {
    let (cb_x, cb_y, cb_w, cb_h) = cb_rect;
    let cid = oof.node_id;
    let cst = ctx.style(cid).clone();
    if cst.display == DisplayV2::None {
        return;
    }
    let cb_size = Size { width: Some(cb_w), height: Some(cb_h) };
    let pad = resolve_padding(&cst, Some(cb_w));
    let bdr = resolve_border(&cst);
    let pb = Size { width: pad.sum_h() + bdr.sum_h(), height: pad.sum_v() + bdr.sum_v() };
    let (style_known, min_sz, max_sz) = resolve_style_dims(&cst, cb_size, pb);
    let inset = resolve_inset(&cst, cb_size);
    let margin = resolve_margin(&cst, Some(cb_w));

    let tag = ctx.doc.element(cid).map(|e| e.tag.as_str()).unwrap_or("");
    let is_replaced = matches!(tag, "img" | "svg" | "canvas" | "video" | "input" | "textarea" | "select");

    let clamp_known = |sz: Size<Option<f32>>| Size {
        width: sz.width.map(|w| apply_min_max_opt(w, min_sz.width, max_sz.width).max(pb.width)),
        height: sz
            .height
            .map(|h| apply_min_max_opt(h, min_sz.height, max_sz.height).max(pb.height)),
    };
    let mut known = clamp_known(style_known);
    known = clamp_known(apply_aspect_ratio(known, cst.aspect_ratio, cst.box_sizing, pb));

    if known.width.is_none() && !is_replaced {
        if let (Some(l), Some(r)) = (inset.left, inset.right) {
            let w = (cb_w - l - r - margin.left.unwrap_or(0.0) - margin.right.unwrap_or(0.0))
                .max(0.0);
            known.width = Some(apply_min_max_opt(w, min_sz.width, max_sz.width).max(pb.width));
            known = clamp_known(apply_aspect_ratio(known, cst.aspect_ratio, cst.box_sizing, pb));
        }
    }
    if known.height.is_none() && !is_replaced {
        if let (Some(t), Some(b)) = (inset.top, inset.bottom) {
            let h = (cb_h - t - b - margin.top.unwrap_or(0.0) - margin.bottom.unwrap_or(0.0))
                .max(0.0);
            known.height =
                Some(apply_min_max_opt(h, min_sz.height, max_sz.height).max(pb.height));
            known = clamp_known(apply_aspect_ratio(known, cst.aspect_ratio, cst.box_sizing, pb));
        }
    }
    let known_w = known.width;
    let known_h = known.height;

    let avail_w = match (known_w, inset.left, inset.right) {
        (Some(w), _, _) => AvailableSpace::Definite(w),
        (None, Some(l), Some(r)) => AvailableSpace::Definite((cb_w - l - r).max(0.0)),
        _ => AvailableSpace::Definite(cb_w),
    };
    let avail_h = oof_avail_height(known_h, inset.top, inset.bottom, cb_h);

    let measured = if known_w.is_none() || known_h.is_none() {
        let mut m_input = LayoutInput::measure(
            Size { width: known_w, height: known_h },
            cb_size,
            Size { width: avail_w, height: avail_h },
        );
        if known_w.is_none() {
            m_input.available_space.width = AvailableSpace::MaxContent;
        }
        let mut out = compute_layout_depth(ctx, cid, m_input, depth);
        if known_w.is_none() && out.size.width > cb_w {
            let wrap_in = LayoutInput::measure(
                Size { width: None, height: known_h },
                cb_size,
                Size { width: AvailableSpace::Definite(cb_w), height: avail_h },
            );
            out = compute_layout_depth(ctx, cid, wrap_in, depth);
        }
        out.size
    } else {
        Size { width: known_w.unwrap_or(0.0), height: known_h.unwrap_or(0.0) }
    };

    let final_sz = clamp_opt_size(
        Size {
            width: known_w.unwrap_or(measured.width).max(pb.width),
            height: known_h.unwrap_or(measured.height).max(pb.height),
        },
        min_sz,
        max_sz,
    );

    let x = resolve_oof_axis(
        (cb_x, cb_w, final_sz.width, oof.static_pos.x),
        (inset.left, inset.right),
        (margin.left, margin.right),
    );
    let y = resolve_oof_axis(
        (cb_y, cb_h, final_sz.height, oof.static_pos.y),
        (inset.top, inset.bottom),
        (margin.top, margin.bottom),
    );

    let mut lay_in = LayoutInput::layout(
        Size { width: Some(final_sz.width), height: Some(final_sz.height) },
        cb_size,
        Size { width: AvailableSpace::Definite(cb_w), height: avail_h },
    );
    lay_in.definite_height = known_h.is_some();
    let _ = compute_layout_depth(ctx, cid, lay_in, depth);
    if let Some(slot) = ctx.layouts.get_mut(cid) {
        slot.location = Point { x, y };
        slot.cb_node = cb_id;
    }
}

#[inline]
fn oof_avail_height(
    known_h: Option<f32>,
    top: Option<f32>,
    bottom: Option<f32>,
    cb_h: f32,
) -> AvailableSpace {
    match (known_h, top, bottom) {
        (Some(h), _, _) => AvailableSpace::Definite(h),
        (None, Some(t), Some(b)) => AvailableSpace::Definite((cb_h - t - b).max(0.0)),
        _ => AvailableSpace::MaxContent,
    }
}

fn resolve_oof_axis(
    span: (f32, f32, f32, f32),
    inset: (Option<f32>, Option<f32>),
    margin: (Option<f32>, Option<f32>),
) -> f32 {
    let (cb_start, cb_span, item_span, static_pos) = span;
    let (start_inset, end_inset) = inset;
    let (start_margin, end_margin) = margin;
    match (start_inset, end_inset) {
        (Some(s), Some(e)) => {
            let free = cb_span - s - e - item_span;
            match (start_margin, end_margin) {
                (None, None) => cb_start + s + (free / 2.0).max(0.0),
                (None, Some(em)) => cb_start + s + (free - em),
                (Some(sm), _) => cb_start + s + sm,
            }
        }
        (Some(s), None) => cb_start + s + start_margin.unwrap_or(0.0),
        (None, Some(e)) => cb_start + cb_span - e - item_span - end_margin.unwrap_or(0.0),
        (None, None) => static_pos + start_margin.unwrap_or(0.0),
    }
}
