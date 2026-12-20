//! Shared types, W3C box-model helpers, and solver context for recursive layout.

use crate::css_cascade::{BoxSizingV2, DisplayV2, PositionV2, StyleV2};
use crate::css_selectors::MediaEnv;
use crate::css_text::{
    measure_text_single_line_fast, space_width_px, text_width_px_styled, wrap_text_lines_v2,
};
use crate::css_values::eval_length_px;
use crate::html_dom::{Document, NodeId};
use crate::svg_parse::parse_viewbox;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum AvailableSpace {
    Definite(f32),
    MinContent,
    MaxContent,
}

impl AvailableSpace {
    #[inline]
    pub fn into_option(self) -> Option<f32> {
        match self {
            Self::Definite(v) => Some(v),
            Self::MinContent | Self::MaxContent => None,
        }
    }

    #[inline]
    pub fn unwrap_or(self, default: f32) -> f32 {
        match self {
            Self::Definite(v) => v,
            Self::MinContent | Self::MaxContent => default,
        }
    }

    #[inline]
    pub fn map_definite(self, f: impl FnOnce(f32) -> f32) -> Self {
        match self {
            Self::Definite(v) => Self::Definite(f(v)),
            other => other,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RunMode {
    ComputeSize,
    PerformLayout,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SizingMode {
    ContentSize,
    InherentSize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RequestedAxis {
    Both,
    Horizontal,
    Vertical,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Point<T> {
    pub x: T,
    pub y: T,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Size<T> {
    pub width: T,
    pub height: T,
}

impl Size<f32> {
    pub const ZERO: Self = Self { width: 0.0, height: 0.0 };
}

impl<T: Copy> Size<T> {
    #[inline]
    pub fn main(self, is_row: bool) -> T {
        if is_row { self.width } else { self.height }
    }

    #[inline]
    pub fn cross(self, is_row: bool) -> T {
        if is_row { self.height } else { self.width }
    }

    #[inline]
    pub fn from_axes(is_row: bool, main: T, cross: T) -> Self {
        if is_row {
            Self { width: main, height: cross }
        } else {
            Self { width: cross, height: main }
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect<T> {
    pub top: T,
    pub right: T,
    pub bottom: T,
    pub left: T,
}

impl Rect<f32> {
    pub const ZERO: Self = Self { top: 0.0, right: 0.0, bottom: 0.0, left: 0.0 };

    #[inline]
    pub fn sum_h(self) -> f32 {
        self.left + self.right
    }

    #[inline]
    pub fn sum_v(self) -> f32 {
        self.top + self.bottom
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct CollapsibleMarginSet {
    pub positive: f32,
    pub negative: f32,
}

impl CollapsibleMarginSet {
    pub const ZERO: Self = Self { positive: 0.0, negative: 0.0 };

    #[inline]
    pub fn from_margin(m: f32) -> Self {
        if m >= 0.0 {
            Self { positive: m, negative: 0.0 }
        } else {
            Self { positive: 0.0, negative: m }
        }
    }

    #[inline]
    pub fn collapse_with(self, other: Self) -> Self {
        Self {
            positive: self.positive.max(other.positive),
            negative: self.negative.min(other.negative),
        }
    }

    #[inline]
    pub fn resolve(self) -> f32 {
        self.positive + self.negative
    }
}

#[derive(Clone, Copy, Debug)]
pub struct LayoutInput {
    pub run_mode: RunMode,
    pub sizing_mode: SizingMode,
    pub axis: RequestedAxis,
    pub known_dimensions: Size<Option<f32>>,
    pub parent_size: Size<Option<f32>>,
    pub available_space: Size<AvailableSpace>,
    pub vertical_margins_are_collapsible: (bool, bool),
    pub definite_height: bool,
}

impl LayoutInput {
    #[inline]
    pub fn with_mode(
        run_mode: RunMode,
        known_dimensions: Size<Option<f32>>,
        parent_size: Size<Option<f32>>,
        available_space: Size<AvailableSpace>,
    ) -> Self {
        Self {
            run_mode,
            sizing_mode: SizingMode::InherentSize,
            axis: RequestedAxis::Both,
            known_dimensions,
            parent_size,
            available_space,
            vertical_margins_are_collapsible: (false, false),
            definite_height: false,
        }
    }

    #[inline]
    pub fn measure(
        known_dimensions: Size<Option<f32>>,
        parent_size: Size<Option<f32>>,
        available_space: Size<AvailableSpace>,
    ) -> Self {
        Self::with_mode(RunMode::ComputeSize, known_dimensions, parent_size, available_space)
    }

    #[inline]
    pub fn layout(
        known_dimensions: Size<Option<f32>>,
        parent_size: Size<Option<f32>>,
        available_space: Size<AvailableSpace>,
    ) -> Self {
        Self::with_mode(RunMode::PerformLayout, known_dimensions, parent_size, available_space)
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct LayoutOutput {
    pub size: Size<f32>,
    pub content_size: Size<f32>,
    pub first_baseline_y: Option<f32>,
    pub top_margin: CollapsibleMarginSet,
    pub bottom_margin: CollapsibleMarginSet,
    pub margins_can_collapse_through: bool,
}

#[derive(Clone, Debug)]
pub struct SolvedTextRun {
    pub node_id: NodeId,
    pub x: f32,
    pub y: f32,
    pub max_w: f32,
    pub text: String,
}

#[derive(Clone, Debug, Default)]
pub struct NodeLayout {
    pub cb_node: NodeId,
    pub location: Point<f32>,
    pub size: Size<f32>,
    pub content_size: Size<f32>,
    pub padding: Rect<f32>,
    pub border: Rect<f32>,
    pub margin: Rect<f32>,
    pub first_baseline_y: Option<f32>,
    pub text_runs: Vec<SolvedTextRun>,
    pub placed: bool,
}

#[derive(Clone, Copy, Debug)]
pub struct PendingOof {
    pub node_id: NodeId,
    pub static_pos: Point<f32>,
    pub is_fixed: bool,
}

pub struct SolverCtx<'a> {
    pub doc: &'a Document,
    pub styles: &'a [StyleV2],
    pub env: &'a MediaEnv,
    pub layouts: Vec<NodeLayout>,
    pub children_cache: Vec<Option<Vec<NodeId>>>,
    pub measure_cache: Vec<Vec<(u64, LayoutOutput)>>,
    pub pending_oof: Vec<PendingOof>,
    pub(crate) float_shelf: crate::css::float_shelf::FloatShelf,
    pub(crate) float_export: Vec<crate::css::float_shelf::FloatRect>,
}

impl<'a> SolverCtx<'a> {
    #[inline]
    pub fn style(&self, id: NodeId) -> &StyleV2 {
        static DEFAULT: std::sync::OnceLock<StyleV2> = std::sync::OnceLock::new();
        self.styles.get(id).unwrap_or_else(|| DEFAULT.get_or_init(StyleV2::default))
    }

    pub fn composed_children(&mut self, id: NodeId) -> Vec<NodeId> {
        if let Some(Some(cached)) = self.children_cache.get(id) {
            return cached.clone();
        }
        let kids = crate::css_measure::collect_composed_children(self.doc, self.styles, id);
        if let Some(slot) = self.children_cache.get_mut(id) {
            *slot = Some(kids.clone());
        }
        kids
    }
}

#[inline]
pub fn apply_min_max_opt(val: f32, min_v: Option<f32>, max_v: Option<f32>) -> f32 {
    let hi = match max_v {
        Some(mx) => val.min(mx),
        None => val,
    };
    match min_v {
        Some(mn) => hi.max(mn),
        None => hi,
    }
}

#[inline]
pub fn clamp_opt_size(
    size: Size<f32>,
    min_sz: Size<Option<f32>>,
    max_sz: Size<Option<f32>>,
) -> Size<f32> {
    Size {
        width: apply_min_max_opt(size.width, min_sz.width, max_sz.width).max(0.0),
        height: apply_min_max_opt(size.height, min_sz.height, max_sz.height).max(0.0),
    }
}

#[inline]
pub fn resolve_calc_or_pct_px(
    px: Option<u32>,
    pct: Option<f32>,
    calc: Option<(f32, f32)>,
    basis: Option<f32>,
) -> Option<f32> {
    if let Some((offset, ratio)) = calc {
        return basis.map(|b| (offset + ratio * b).max(0.0));
    }
    if let Some(p) = pct {
        return basis.map(|b| (b * p / 100.0).max(0.0));
    }
    px.map(|v| v as f32)
}

#[inline]
pub fn box_adjust(val: Option<f32>, box_sizing: BoxSizingV2, pb: f32) -> Option<f32> {
    val.map(|v| match box_sizing {
        BoxSizingV2::ContentBox => (v + pb).max(0.0),
        BoxSizingV2::BorderBox => v.max(pb),
    })
}

#[inline]
pub fn resolve_padding(st: &StyleV2, parent_w: Option<f32>) -> Rect<f32> {
    let edge = |i: usize| -> f32 {
        match st.padding_pct[i] {
            Some(p) => parent_w.map_or(st.padding[i] as f32, |w| (w * p / 100.0).max(0.0)),
            None => st.padding[i] as f32,
        }
    };
    Rect { top: edge(0), right: edge(1), bottom: edge(2), left: edge(3) }
}

#[inline]
pub fn resolve_border(st: &StyleV2) -> Rect<f32> {
    Rect {
        top: st.border_widths[0] as f32,
        right: st.border_widths[1] as f32,
        bottom: st.border_widths[2] as f32,
        left: st.border_widths[3] as f32,
    }
}

#[inline]
pub fn resolve_margin(st: &StyleV2, parent_w: Option<f32>) -> Rect<Option<f32>> {
    let side = |auto_f: bool, i: usize| -> Option<f32> {
        if auto_f {
            None
        } else if let Some(p) = st.margin_pct[i] {
            Some(parent_w.map_or(st.margin[i] as f32, |w| w * p / 100.0))
        } else {
            Some(st.margin[i] as f32)
        }
    };
    Rect {
        top: side(st.margin_top_auto, 0),
        right: side(st.margin_right_auto, 1),
        bottom: side(st.margin_bottom_auto, 2),
        left: side(st.margin_left_auto, 3),
    }
}

#[inline]
pub fn resolve_inset(st: &StyleV2, cb_size: Size<Option<f32>>) -> Rect<Option<f32>> {
    let resolve_axis = |px: Option<i32>, pct: Option<f32>, basis: Option<f32>| -> Option<f32> {
        if let Some(p) = pct {
            basis.map(|b| b * p / 100.0)
        } else {
            px.map(|v| v as f32)
        }
    };
    Rect {
        top: resolve_axis(st.top, st.inset_pct[0], cb_size.height),
        right: resolve_axis(st.right, st.inset_pct[1], cb_size.width),
        bottom: resolve_axis(st.bottom, st.inset_pct[2], cb_size.height),
        left: resolve_axis(st.left, st.inset_pct[3], cb_size.width),
    }
}

pub fn resolve_style_dims(
    st: &StyleV2,
    parent_size: Size<Option<f32>>,
    pb: Size<f32>,
) -> (Size<Option<f32>>, Size<Option<f32>>, Size<Option<f32>>) {
    let w = box_adjust(
        resolve_calc_or_pct_px(st.width, st.width_pct, st.width_calc, parent_size.width),
        st.box_sizing,
        pb.width,
    );
    let h = box_adjust(
        resolve_calc_or_pct_px(st.height, st.height_pct, st.height_calc, parent_size.height),
        st.box_sizing,
        pb.height,
    );
    let min_w = box_adjust(
        resolve_calc_or_pct_px(st.min_width, st.min_width_pct, None, parent_size.width),
        st.box_sizing,
        pb.width,
    );
    let max_w = box_adjust(
        resolve_calc_or_pct_px(st.max_width, st.max_width_pct, None, parent_size.width),
        st.box_sizing,
        pb.width,
    );
    let min_h = box_adjust(
        resolve_calc_or_pct_px(st.min_height, st.min_height_pct, None, parent_size.height),
        st.box_sizing,
        pb.height,
    );
    let max_h = box_adjust(
        resolve_calc_or_pct_px(st.max_height, st.max_height_pct, None, parent_size.height),
        st.box_sizing,
        pb.height,
    );
    (
        Size { width: w, height: h },
        Size { width: min_w, height: min_h },
        Size { width: max_w, height: max_h },
    )
}

pub fn apply_aspect_ratio(
    known: Size<Option<f32>>,
    ar: Option<(u32, u32)>,
    box_sizing: BoxSizingV2,
    pb: Size<f32>,
) -> Size<Option<f32>> {
    let Some((aw, ah)) = ar else { return known };
    if aw == 0 || ah == 0 {
        return known;
    }
    let ratio = aw as f32 / ah as f32;
    match (known.width, known.height) {
        (Some(w), None) => {
            let h = match box_sizing {
                BoxSizingV2::ContentBox => ((w - pb.width).max(0.0) / ratio) + pb.height,
                BoxSizingV2::BorderBox => w / ratio,
            };
            Size { width: Some(w), height: Some(h.max(pb.height)) }
        }
        (None, Some(h)) => {
            let w = match box_sizing {
                BoxSizingV2::ContentBox => ((h - pb.height).max(0.0) * ratio) + pb.width,
                BoxSizingV2::BorderBox => h * ratio,
            };
            Size { width: Some(w.max(pb.width)), height: Some(h) }
        }
        _ => known,
    }
}

pub fn measure_text_box(text: &str, st: &StyleV2, avail_w: AvailableSpace) -> Size<f32> {
    if text.trim().is_empty() && !st.preserve_newlines {
        return Size::ZERO;
    }
    if !st.preserve_newlines && !st.nowrap {
        let sp = space_width_px(st.font_size, st.font_bold, st.font_mono);
        let mut cur_w = 0u32;
        let mut max_w = 0u32;
        let mut lines = 0u32;
        for word in text.split_whitespace() {
            let ww = text_width_px_styled(word, st.font_size, st.font_bold, st.font_mono);
            let new_line = match avail_w {
                AvailableSpace::MinContent => true,
                AvailableSpace::MaxContent => lines == 0,
                AvailableSpace::Definite(w) => {
                    lines == 0
                        || cur_w.saturating_add(sp).saturating_add(ww) > w.max(0.0) as u32
                }
            };
            if new_line {
                cur_w = ww;
                lines = lines.saturating_add(1);
            } else {
                cur_w = cur_w.saturating_add(sp).saturating_add(ww);
            }
            max_w = max_w.max(cur_w);
        }
        let mh = lines.max(1).saturating_mul(st.line_height);
        return Size { width: max_w as f32, height: mh as f32 };
    }
    let wrap_w = match avail_w {
        AvailableSpace::Definite(w) => w.max(1.0) as u32,
        AvailableSpace::MinContent => 1,
        AvailableSpace::MaxContent => 10_000,
    };
    if let Some((mw, line_cnt)) = measure_text_single_line_fast(
        text,
        st.font_size,
        st.font_bold,
        wrap_w,
        st.preserve_newlines,
        st.nowrap,
        st.font_mono,
    ) {
        let mh = (line_cnt.max(1) as u32).saturating_mul(st.line_height);
        let out_w = match avail_w {
            AvailableSpace::Definite(w) => (mw as f32).min(w.max(0.0)),
            _ => mw as f32,
        };
        return Size { width: out_w, height: mh as f32 };
    }
    let lines = wrap_text_lines_v2(
        text,
        st.font_size,
        st.font_bold,
        wrap_w,
        st.preserve_newlines,
        st.nowrap,
        st.font_mono,
    );
    let mw = lines
        .iter()
        .map(|l| text_width_px_styled(l, st.font_size, st.font_bold, st.font_mono))
        .max()
        .unwrap_or(0);
    let mh = (lines.len().max(1) as u32).saturating_mul(st.line_height);
    let out_w = match avail_w {
        AvailableSpace::Definite(w) => (mw as f32).min(w.max(0.0)),
        _ => mw as f32,
    };
    Size { width: out_w, height: mh as f32 }
}

#[derive(Clone, Copy, Debug)]
pub struct ReplacedMeasure {
    pub size: Size<f32>,
    pub aspect_ratio: Option<(f32, f32)>,
}

#[inline]
fn positive_ratio_pair(w: f32, h: f32) -> Option<(f32, f32)> {
    if w > 0.0 && h > 0.0 && w.is_finite() && h.is_finite() {
        Some((w, h))
    } else {
        None
    }
}

fn parse_replaced_attr_dims(
    ctx: &SolverCtx<'_>,
    id: NodeId,
    st: &StyleV2,
    aw_u32: u32,
) -> (Option<f32>, Option<f32>) {
    let attr_w = ctx
        .doc
        .get_attr(id, "width")
        .and_then(|v| eval_length_px(v, aw_u32, st.font_size, ctx.env))
        .map(|n| n.max(0) as f32);
    let attr_h = ctx
        .doc
        .get_attr(id, "height")
        .and_then(|v| eval_length_px(v, ctx.env.viewport_h, st.font_size, ctx.env))
        .map(|n| n.max(0) as f32);
    (attr_w, attr_h)
}

/// Resolves replaced-element intrinsic content size and optional intrinsic aspect ratio.
pub fn measure_replaced_with_ratio(
    ctx: &SolverCtx<'_>,
    id: NodeId,
    tag: &str,
    st: &StyleV2,
    avail_w: AvailableSpace,
) -> Option<ReplacedMeasure> {
    let aw_u32 = match avail_w {
        AvailableSpace::Definite(w) => w.max(0.0) as u32,
        AvailableSpace::MinContent => 0,
        AvailableSpace::MaxContent => ctx.env.viewport_w.max(1024),
    };
    match tag {
        "input" | "textarea" | "select" => {
            let size = if st.box_sizing == BoxSizingV2::ContentBox {
                let pb_w = resolve_padding(st, None).sum_h() + resolve_border(st).sum_h();
                let pb_h = resolve_padding(st, None).sum_v() + resolve_border(st).sum_v();
                Size { width: (220.0 - pb_w).max(0.0), height: (30.0 - pb_h).max(0.0) }
            } else {
                Size { width: 220.0, height: 30.0 }
            };
            Some(ReplacedMeasure { size, aspect_ratio: None })
        }
        "img" => {
            let (attr_w, attr_h) = parse_replaced_attr_dims(ctx, id, st, aw_u32);
            let nat = ctx
                .doc
                .img_natural_size(id)
                .and_then(|(nw, nh)| positive_ratio_pair(nw as f32, nh as f32));
            let (w, h) = match (attr_w, attr_h, nat) {
                (Some(aw), Some(ah), _) => (aw, ah),
                (Some(aw), None, Some((nw, nh))) => (aw, aw * nh / nw),
                (None, Some(ah), Some((nw, nh))) => (ah * nw / nh, ah),
                (None, None, Some((nw, nh))) => (nw, nh),
                (Some(aw), None, None) => {
                    (aw, if aw > 0.0 { aw * 9.0 / 16.0 } else { 150.0 })
                }
                (None, Some(ah), None) => ((ah * 2.0).min(300.0), ah),
                (None, None, None) => (300.0, 150.0),
            };
            let aspect_ratio = if (attr_w.is_some() && attr_h.is_some()) || nat.is_some() {
                positive_ratio_pair(w, h)
            } else {
                None
            };
            Some(ReplacedMeasure { size: Size { width: w, height: h }, aspect_ratio })
        }
        "svg" => {
            let (attr_w, attr_h) = parse_replaced_attr_dims(ctx, id, st, aw_u32);
            let vb = ctx.doc.get_attr(id, "viewbox").and_then(parse_viewbox);
            if attr_w.is_none()
                && attr_h.is_none()
                && st.width.is_none()
                && st.height.is_none()
                && st.aspect_ratio.is_none()
                && vb.is_none()
            {
                return Some(ReplacedMeasure { size: Size::ZERO, aspect_ratio: None });
            }
            let (fw, fh) = match (attr_w, attr_h, vb) {
                (Some(w), Some(h), _) => (w, h),
                (Some(w), None, Some(v)) if v.width > 0.0 => (w, (w * v.height / v.width).max(1.0)),
                (None, Some(h), Some(v)) if v.height > 0.0 => ((h * v.width / v.height).max(1.0), h),
                (None, None, Some(v)) => (v.width.max(1.0), v.height.max(1.0)),
                (Some(w), None, _) => (w, 150.0),
                (None, Some(h), _) => (300.0, h),
                (None, None, None) => (300.0, 150.0),
            };
            let aspect_ratio = if vb.is_some() || (attr_w.is_some() && attr_h.is_some()) {
                positive_ratio_pair(fw, fh)
            } else {
                None
            };
            Some(ReplacedMeasure { size: Size { width: fw, height: fh }, aspect_ratio })
        }
        "canvas" | "video" => {
            let (attr_w, attr_h) = parse_replaced_attr_dims(ctx, id, st, aw_u32);
            let (def_w, def_h) = if tag == "canvas" { (200.0, 120.0) } else { (300.0, 150.0) };
            let aspect_ratio = match (attr_w, attr_h) {
                (Some(aw), Some(ah)) => positive_ratio_pair(aw, ah),
                _ => None,
            };
            Some(ReplacedMeasure {
                size: Size { width: attr_w.unwrap_or(def_w), height: attr_h.unwrap_or(def_h) },
                aspect_ratio,
            })
        }
        _ => None,
    }
}

/// Transfers CSS min/max constraints across an intrinsic aspect ratio when both axes are `auto`.
pub fn resolve_replaced_auto_size(
    nat_w: f32,
    nat_h: f32,
    min_sz: Size<Option<f32>>,
    max_sz: Size<Option<f32>>,
) -> Size<f32> {
    let Some((aw, ah)) = positive_ratio_pair(nat_w, nat_h) else {
        return clamp_opt_size(Size { width: nat_w.max(0.0), height: nat_h.max(0.0) }, min_sz, max_sz);
    };
    let ratio = aw / ah;
    let (mut cw, mut ch) = (aw, ah);
    let over_w = max_sz.width.is_some_and(|mx| cw > mx);
    let over_h = max_sz.height.is_some_and(|mx| ch > mx);
    if over_w && over_h {
        let mx_w = max_sz.width.unwrap_or(cw);
        let mx_h = max_sz.height.unwrap_or(ch);
        if mx_w / cw <= mx_h / ch {
            cw = mx_w;
            ch = apply_min_max_opt(cw / ratio, min_sz.height, max_sz.height);
        } else {
            ch = mx_h;
            cw = apply_min_max_opt(ch * ratio, min_sz.width, max_sz.width);
        }
    } else if over_w {
        cw = max_sz.width.unwrap_or(cw);
        ch = apply_min_max_opt(cw / ratio, min_sz.height, max_sz.height);
    } else if over_h {
        ch = max_sz.height.unwrap_or(ch);
        cw = apply_min_max_opt(ch * ratio, min_sz.width, max_sz.width);
    }
    let under_w = min_sz.width.is_some_and(|mn| cw < mn);
    let under_h = min_sz.height.is_some_and(|mn| ch < mn);
    if under_w && under_h {
        let mn_w = min_sz.width.unwrap_or(cw);
        let mn_h = min_sz.height.unwrap_or(ch);
        if mn_w / cw.max(1.0) >= mn_h / ch.max(1.0) {
            cw = apply_min_max_opt(mn_w, None, max_sz.width);
            ch = apply_min_max_opt(cw / ratio, min_sz.height, max_sz.height);
        } else {
            ch = apply_min_max_opt(mn_h, None, max_sz.height);
            cw = apply_min_max_opt(ch * ratio, min_sz.width, max_sz.width);
        }
    } else if under_w {
        cw = apply_min_max_opt(min_sz.width.unwrap_or(cw), None, max_sz.width);
        ch = apply_min_max_opt(cw / ratio, min_sz.height, max_sz.height);
    } else if under_h {
        ch = apply_min_max_opt(min_sz.height.unwrap_or(ch), None, max_sz.height);
        cw = apply_min_max_opt(ch * ratio, min_sz.width, max_sz.width);
    }
    Size { width: cw.max(0.0), height: ch.max(0.0) }
}

#[inline]
pub fn is_out_of_flow(st: &StyleV2) -> bool {
    matches!(st.position, PositionV2::Absolute | PositionV2::Fixed)
}

#[inline]
pub fn establishes_abs_cb(st: &StyleV2, tag: &str) -> bool {
    st.position != PositionV2::Static || st.has_transform || tag.is_empty()
}

#[inline]
pub fn establishes_bfc_v2(st: &StyleV2, tag: &str) -> bool {
    st.overflow_hidden
        || st.float_mode != crate::css_cascade::FloatV2::None
        || is_out_of_flow(st)
        || matches!(
            st.display,
            DisplayV2::InlineBlock
                | DisplayV2::Flex
                | DisplayV2::Grid
                | DisplayV2::Table
                | DisplayV2::InlineTable
                | DisplayV2::TableCell
        )
        || tag == "html"
}

#[inline]
pub fn quantize_key(input: &LayoutInput) -> u64 {
    let q = |opt: Option<f32>| -> u64 {
        match opt {
            None => 0xFFFF_FFFF,
            Some(v) => ((v * 16.0).round() as i32 as u32) as u64,
        }
    };
    let qa = |av: AvailableSpace| -> u64 {
        match av {
            AvailableSpace::Definite(v) => ((v * 16.0).round() as i32 as u32) as u64,
            AvailableSpace::MinContent => 0xFFFF_FFFE,
            AvailableSpace::MaxContent => 0xFFFF_FFFD,
        }
    };
    let mut h = 0x9E37_79B9_7F4A_7C15u64;
    for part in [
        q(input.known_dimensions.width),
        q(input.known_dimensions.height),
        q(input.parent_size.width),
        q(input.parent_size.height),
        qa(input.available_space.width),
        qa(input.available_space.height),
        (input.sizing_mode as u64)
            | ((input.axis as u64) << 2)
            | (u64::from(input.definite_height) << 4),
    ] {
        h ^= part.wrapping_add(0x9E37_79B9_7F4A_7C15)
            .wrapping_add(h << 6)
            .wrapping_add(h >> 2);
    }
    h
}
