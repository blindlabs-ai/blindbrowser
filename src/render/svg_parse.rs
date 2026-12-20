//! SVG viewBox, attribute/style parsing, 2D affine transforms, and path command parser.

use crate::css_cascade::{
    StyleV2, SvgCssPaint, SVG_EXP_FILL, SVG_EXP_FILL_OP, SVG_EXP_STROKE, SVG_EXP_STROKE_OP,
    SVG_EXP_STROKE_W,
};
use crate::css_layout::{ColorRgba, RectU32};
use crate::css_props::parse_color;
use crate::html_dom::{Document, NodeId};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ViewBox {
    pub min_x: f32,
    pub min_y: f32,
    pub width: f32,
    pub height: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum FillRule {
    NonZero,
    EvenOdd,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TextAnchor {
    Start,
    Middle,
    End,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DominantBaseline {
    Auto,
    Central,
    Middle,
    Hanging,
}

pub const AFFINE_IDENTITY: [f32; 6] = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];

/// Multiplies two 2D affine matrices `[a, b, c, d, e, f]` over any scalar ring.
pub(crate) fn mul_affine_2d<T>(a: [T; 6], b: [T; 6]) -> [T; 6]
where
    T: Copy + core::ops::Add<Output = T> + core::ops::Mul<Output = T>,
{
    [
        a[0] * b[0] + a[2] * b[1],
        a[1] * b[0] + a[3] * b[1],
        a[0] * b[2] + a[2] * b[3],
        a[1] * b[2] + a[3] * b[3],
        a[0] * b[4] + a[2] * b[5] + a[4],
        a[1] * b[4] + a[3] * b[5] + a[5],
    ]
}

pub(crate) fn mul_affine(a: [f32; 6], b: [f32; 6]) -> [f32; 6] {
    mul_affine_2d(a, b)
}

#[inline]
pub(crate) fn apply_affine(m: [f32; 6], x: f32, y: f32) -> (f32, f32) {
    (m[0] * x + m[2] * y + m[4], m[1] * x + m[3] * y + m[5])
}

pub(crate) fn inv_affine(m: [f32; 6]) -> [f32; 6] {
    let det = f64::from(m[0]) * f64::from(m[3]) - f64::from(m[1]) * f64::from(m[2]);
    if det.abs() < 1e-12 || !det.is_finite() {
        return AFFINE_IDENTITY;
    }
    let inv_det = 1.0 / det;
    let a = (f64::from(m[3]) * inv_det) as f32;
    let b = (-f64::from(m[1]) * inv_det) as f32;
    let c = (-f64::from(m[2]) * inv_det) as f32;
    let d = (f64::from(m[0]) * inv_det) as f32;
    let e = (-(f64::from(a) * f64::from(m[4]) + f64::from(c) * f64::from(m[5]))) as f32;
    let f = (-(f64::from(b) * f64::from(m[4]) + f64::from(d) * f64::from(m[5]))) as f32;
    [a, b, c, d, e, f]
}

pub(crate) fn parse_svg_transform(raw: &str) -> [f32; 6] {
    let mut mat = AFFINE_IDENTITY;
    for part in raw.split_inclusive(')') {
        let seg = part.trim();
        let Some((name_raw, args_raw)) = seg.split_once('(') else {
            continue;
        };
        let name = name_raw.trim().to_ascii_lowercase();
        let args = parse_f32_list(args_raw.trim_end_matches(')'));
        let step = match name.as_str() {
            "translate" => {
                let tx = args.first().copied().unwrap_or(0.0);
                let ty = args.get(1).copied().unwrap_or(0.0);
                if tx.is_finite() && ty.is_finite() {
                    [1.0, 0.0, 0.0, 1.0, tx, ty]
                } else {
                    continue;
                }
            }
            "scale" => {
                let sx = args.first().copied().unwrap_or(1.0);
                let sy = args.get(1).copied().unwrap_or(sx);
                if sx.is_finite() && sy.is_finite() {
                    [sx, 0.0, 0.0, sy, 0.0, 0.0]
                } else {
                    continue;
                }
            }
            "rotate" => {
                let Some(&deg) = args.first() else { continue };
                if !deg.is_finite() {
                    continue;
                }
                let (s, c) = deg.to_radians().sin_cos();
                let cx = args.get(1).copied().unwrap_or(0.0);
                let cy = args.get(2).copied().unwrap_or(0.0);
                if cx != 0.0 || cy != 0.0 {
                    let t1 = [1.0, 0.0, 0.0, 1.0, cx, cy];
                    let r = [c, s, -s, c, 0.0, 0.0];
                    let t2 = [1.0, 0.0, 0.0, 1.0, -cx, -cy];
                    mul_affine(t1, mul_affine(r, t2))
                } else {
                    [c, s, -s, c, 0.0, 0.0]
                }
            }
            "skewx" => {
                let Some(&deg) = args.first() else { continue };
                if !deg.is_finite() {
                    continue;
                }
                [1.0, 0.0, deg.to_radians().tan(), 1.0, 0.0, 0.0]
            }
            "skewy" => {
                let Some(&deg) = args.first() else { continue };
                if !deg.is_finite() {
                    continue;
                }
                [1.0, deg.to_radians().tan(), 0.0, 1.0, 0.0, 0.0]
            }
            "matrix" if args.len() >= 6 && args[..6].iter().all(|v| v.is_finite()) => {
                [args[0], args[1], args[2], args[3], args[4], args[5]]
            }
            _ => continue,
        };
        mat = mul_affine(mat, step);
    }
    mat
}

pub fn parse_viewbox(raw: &str) -> Option<ViewBox> {
    let n = parse_f32_list(raw);
    let (min_x, min_y, width, height) = (*n.first()?, *n.get(1)?, *n.get(2)?, *n.get(3)?);
    (width > 0.0 && height > 0.0).then_some(ViewBox { min_x, min_y, width, height })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SvgAlign {
    None,
    Grid(u8, u8),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct PreserveAspectRatio {
    pub(crate) align: SvgAlign,
    pub(crate) slice: bool,
}

impl Default for PreserveAspectRatio {
    fn default() -> Self {
        Self { align: SvgAlign::Grid(1, 1), slice: false }
    }
}

pub(crate) fn parse_preserve_aspect_ratio(raw: &str) -> PreserveAspectRatio {
    let mut toks = raw.split_ascii_whitespace();
    let Some(first) = toks.next() else {
        return PreserveAspectRatio::default();
    };
    let align_tok = if first.eq_ignore_ascii_case("defer") {
        let Some(next) = toks.next() else {
            return PreserveAspectRatio::default();
        };
        next
    } else {
        first
    };
    let align = match align_tok.to_ascii_lowercase().as_str() {
        "none" => SvgAlign::None,
        "xminymin" => SvgAlign::Grid(0, 0),
        "xmidymin" => SvgAlign::Grid(1, 0),
        "xmaxymin" => SvgAlign::Grid(2, 0),
        "xminymid" => SvgAlign::Grid(0, 1),
        "xmidymid" => SvgAlign::Grid(1, 1),
        "xmaxymid" => SvgAlign::Grid(2, 1),
        "xminymax" => SvgAlign::Grid(0, 2),
        "xmidymax" => SvgAlign::Grid(1, 2),
        "xmaxymax" => SvgAlign::Grid(2, 2),
        _ => return PreserveAspectRatio::default(),
    };
    let slice = match toks.next() {
        None => false,
        Some(ms) if ms.eq_ignore_ascii_case("meet") => false,
        Some(ms) if ms.eq_ignore_ascii_case("slice") => true,
        Some(_) => return PreserveAspectRatio::default(),
    };
    if toks.next().is_some() {
        return PreserveAspectRatio::default();
    }
    if align == SvgAlign::None {
        return PreserveAspectRatio { align: SvgAlign::None, slice: false };
    }
    PreserveAspectRatio { align, slice }
}

pub(crate) fn compute_viewbox_mapping(
    vb: ViewBox,
    dst_x: f32,
    dst_y: f32,
    dst_w: f32,
    dst_h: f32,
    par: PreserveAspectRatio,
) -> (f32, f32, f32, f32) {
    if !vb.width.is_finite()
        || !vb.height.is_finite()
        || !dst_w.is_finite()
        || !dst_h.is_finite()
        || vb.width <= 0.0
        || vb.height <= 0.0
        || dst_w <= 0.0
        || dst_h <= 0.0
    {
        return (dst_x, dst_y, 1.0, 1.0);
    }
    let sx = (f64::from(dst_w) * recip_f64_pos(f64::from(vb.width))) as f32;
    let sy = (f64::from(dst_h) * recip_f64_pos(f64::from(vb.height))) as f32;
    match par.align {
        SvgAlign::None => (dst_x, dst_y, sx, sy),
        SvgAlign::Grid(ax, ay) => {
            let s = if par.slice { sx.max(sy) } else { sx.min(sy) };
            let sw = vb.width * s;
            let sh = vb.height * s;
            let ox = dst_x + match ax { 0 => 0.0, 1 => (dst_w - sw) * 0.5, _ => dst_w - sw };
            let oy = dst_y + match ay { 0 => 0.0, 1 => (dst_h - sh) * 0.5, _ => dst_h - sh };
            (ox, oy, s, s)
        }
    }
}

#[derive(Clone, Copy)]
#[repr(C, align(64))]
pub(crate) struct SvgCtx {
    pub(crate) vb: ViewBox,
    pub(crate) dst: RectU32,
    pub(crate) vb_ox: f32,
    pub(crate) vb_oy: f32,
    pub(crate) vb_sx: f32,
    pub(crate) vb_sy: f32,
    pub(crate) transform: [f32; 6],
    pub(crate) current_color: ColorRgba,
    pub(crate) fill: Option<ColorRgba>,
    pub(crate) stroke: Option<ColorRgba>,
    pub(crate) stroke_w: u32,
    pub(crate) stroke_w_f32: f32,
    pub(crate) fill_rule: FillRule,
    pub(crate) opacity: f32,
    pub(crate) text_anchor: TextAnchor,
    pub(crate) dominant_baseline: DominantBaseline,
    pub(crate) font_size: f32,
    pub(crate) font_bold: bool,
}

impl SvgCtx {
    pub(crate) fn with_viewbox(
        vb: ViewBox,
        dst: RectU32,
        box_f32: (f32, f32, f32, f32),
        par: PreserveAspectRatio,
        transform: [f32; 6],
        current_color: ColorRgba,
        fill: Option<ColorRgba>,
        stroke: Option<ColorRgba>,
        stroke_w_raw: f32,
        fill_rule: FillRule,
        opacity: f32,
    ) -> Self {
        let (vb_ox, vb_oy, vb_sx, vb_sy) =
            compute_viewbox_mapping(vb, box_f32.0, box_f32.1, box_f32.2, box_f32.3, par);
        let sw_scale = if (vb_sx - vb_sy).abs() < 1e-6 {
            vb_sx
        } else {
            ((vb_sx * vb_sx + vb_sy * vb_sy) * 0.5).sqrt()
        };
        let sw_eff = (stroke_w_raw.max(0.0) * sw_scale).max(0.0);
        Self {
            vb,
            dst,
            vb_ox,
            vb_oy,
            vb_sx,
            vb_sy,
            transform,
            current_color,
            fill,
            stroke,
            stroke_w: sw_eff.round().max(1.0) as u32,
            stroke_w_f32: sw_eff,
            fill_rule,
            opacity,
            text_anchor: TextAnchor::Start,
            dominant_baseline: DominantBaseline::Auto,
            font_size: 14.0,
            font_bold: false,
        }
    }

    pub(crate) fn inherit_text_style(mut self, doc: &Document, id: NodeId) -> Self {
        self.text_anchor = resolve_text_anchor(doc, id, self.text_anchor);
        self.dominant_baseline = resolve_dominant_baseline(doc, id, self.dominant_baseline);
        self.font_size = resolve_svg_font_size(doc, id, self.font_size);
        self.font_bold = resolve_svg_font_bold(doc, id, self.font_bold);
        self
    }

    pub(crate) fn with_parent_text(mut self, parent: Self) -> Self {
        self.text_anchor = parent.text_anchor;
        self.dominant_baseline = parent.dominant_baseline;
        self.font_size = parent.font_size;
        self.font_bold = parent.font_bold;
        self
    }

    pub(crate) fn map_vb(self, x: f32, y: f32) -> (f32, f32) {
        (
            self.vb_ox + (x - self.vb.min_x) * self.vb_sx,
            self.vb_oy + (y - self.vb.min_y) * self.vb_sy,
        )
    }

    pub(crate) fn tx(self, x: f32, y: f32) -> (f32, f32) {
        let (ax, ay) = apply_affine(self.transform, x, y);
        self.map_vb(ax, ay)
    }

    pub(crate) fn scale_axis(self, v: f32, vertical: bool) -> f32 {
        let (a, b, vb_scale) = if vertical {
            (self.transform[2], self.transform[3], self.vb_sy)
        } else {
            (self.transform[0], self.transform[1], self.vb_sx)
        };
        let scale = (a * a + b * b).sqrt();
        v * scale * vb_scale
    }

    pub(crate) fn stroke_vb_scale(self) -> f32 {
        if (self.vb_sx - self.vb_sy).abs() < 1e-6 {
            self.vb_sx
        } else {
            ((self.vb_sx * self.vb_sx + self.vb_sy * self.vb_sy) * 0.5).sqrt()
        }
    }

    pub(crate) fn is_axis_aligned_positive(self) -> bool {
        self.transform[1].abs() < 1e-5
            && self.transform[2].abs() < 1e-5
            && self.transform[0] > 0.0
            && self.transform[3] > 0.0
    }

    pub(crate) fn is_uniform_axis_aligned(self) -> bool {
        self.is_axis_aligned_positive()
            && (self.scale_axis(1.0, false) - self.scale_axis(1.0, true)).abs() < 1e-4
    }

    pub(crate) fn world_affine(self) -> [f32; 6] {
        let vb_mat = [
            self.vb_sx,
            0.0,
            0.0,
            self.vb_sy,
            self.vb_ox - self.vb.min_x * self.vb_sx,
            self.vb_oy - self.vb.min_y * self.vb_sy,
        ];
        mul_affine(vb_mat, self.transform)
    }
}

struct SvgPathCursor<'a> {
    src: &'a str,
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> SvgPathCursor<'a> {
    fn new(src: &'a str) -> Self {
        Self { src, bytes: src.as_bytes(), pos: 0 }
    }

    fn skip_sep(&mut self) {
        while let Some(&b) = self.bytes.get(self.pos) {
            if b == b',' || b.is_ascii_whitespace() {
                self.pos = self.pos.saturating_add(1);
            } else {
                break;
            }
        }
    }

    fn peek_cmd(&mut self) -> Option<char> {
        self.skip_sep();
        let &b = self.bytes.get(self.pos)?;
        if b.is_ascii_alphabetic() {
            Some(b as char)
        } else {
            None
        }
    }

    fn consume_cmd(&mut self) -> Option<char> {
        let ch = self.peek_cmd()?;
        self.pos = self.pos.saturating_add(1);
        Some(ch)
    }

    fn next_number(&mut self) -> Option<f32> {
        self.skip_sep();
        let start = self.pos;
        let len = self.bytes.len();
        if start >= len {
            return None;
        }
        if matches!(self.bytes.get(self.pos), Some(b'+' | b'-')) {
            self.pos = self.pos.saturating_add(1);
        }
        let mut saw_digit = false;
        while let Some(&b) = self.bytes.get(self.pos) {
            if b.is_ascii_digit() {
                saw_digit = true;
                self.pos = self.pos.saturating_add(1);
            } else {
                break;
            }
        }
        if self.bytes.get(self.pos) == Some(&b'.') {
            self.pos = self.pos.saturating_add(1);
            while let Some(&b) = self.bytes.get(self.pos) {
                if b.is_ascii_digit() {
                    saw_digit = true;
                    self.pos = self.pos.saturating_add(1);
                } else {
                    break;
                }
            }
        }
        if !saw_digit {
            self.pos = start;
            return None;
        }
        if matches!(self.bytes.get(self.pos), Some(b'e' | b'E')) {
            let exp_save = self.pos;
            self.pos = self.pos.saturating_add(1);
            if matches!(self.bytes.get(self.pos), Some(b'+' | b'-')) {
                self.pos = self.pos.saturating_add(1);
            }
            let mut exp_digits = false;
            while let Some(&b) = self.bytes.get(self.pos) {
                if b.is_ascii_digit() {
                    exp_digits = true;
                    self.pos = self.pos.saturating_add(1);
                } else {
                    break;
                }
            }
            if !exp_digits {
                self.pos = exp_save;
            }
        }
        self.src.get(start..self.pos)?.parse::<f32>().ok().filter(|v| v.is_finite())
    }

    /// Packed 1-bit SVG arc flags (`0`/`1` without separator) are parsed strictly inside `A`/`a`.
    fn next_arc_flag(&mut self) -> Option<bool> {
        self.skip_sep();
        match self.bytes.get(self.pos) {
            Some(b'0') => {
                self.pos = self.pos.saturating_add(1);
                Some(false)
            }
            Some(b'1') => {
                self.pos = self.pos.saturating_add(1);
                Some(true)
            }
            _ => None,
        }
    }
}

fn sample_quad_bezier(
    ctx: SvgCtx,
    p0: (f32, f32),
    p1: (f32, f32),
    p2: (f32, f32),
) -> [(f32, f32); 12] {
    const INV_STEPS: f32 = 1.0 / 12.0;
    let mut out = [(0.0f32, 0.0f32); 12];
    for (idx, slot) in out.iter_mut().enumerate() {
        let t = (idx + 1) as f32 * INV_STEPS;
        let mt = 1.0 - t;
        let qx = mt * mt * p0.0 + 2.0 * mt * t * p1.0 + t * t * p2.0;
        let qy = mt * mt * p0.1 + 2.0 * mt * t * p1.1 + t * t * p2.1;
        *slot = ctx.tx(qx, qy);
    }
    out
}

fn sample_cubic_bezier(
    ctx: SvgCtx,
    p0: (f32, f32),
    p1: (f32, f32),
    p2: (f32, f32),
    p3: (f32, f32),
) -> [(f32, f32); 16] {
    const INV_STEPS: f32 = 1.0 / 16.0;
    let mut out = [(0.0f32, 0.0f32); 16];
    for (idx, slot) in out.iter_mut().enumerate() {
        let t = (idx + 1) as f32 * INV_STEPS;
        let mt = 1.0 - t;
        let cx = mt * mt * mt * p0.0
            + 3.0 * mt * mt * t * p1.0
            + 3.0 * mt * t * t * p2.0
            + t * t * t * p3.0;
        let cy = mt * mt * mt * p0.1
            + 3.0 * mt * mt * t * p1.1
            + 3.0 * mt * t * t * p2.1
            + t * t * t * p3.1;
        *slot = ctx.tx(cx, cy);
    }
    out
}

#[inline]
fn recip_f64_pos(d: f64) -> f64 {
    if d <= 1e-12 || !d.is_finite() {
        return 0.0;
    }
    let mut y = f64::from_bits(0x7FDF_FFFF_FFFF_FFFFu64.saturating_sub(d.to_bits()));
    y = y * (2.0 - d * y);
    y = y * (2.0 - d * y);
    y = y * (2.0 - d * y);
    y = y * (2.0 - d * y);
    y * (2.0 - d * y)
}

fn svg_vec_angle(ux: f64, uy: f64, vx: f64, vy: f64) -> f64 {
    let dot = ux * vx + uy * vy;
    let len = ((ux * ux + uy * uy) * (vx * vx + vy * vy)).sqrt();
    let inv_len = recip_f64_pos(len);
    if inv_len == 0.0 {
        return 0.0;
    }
    let ratio = (dot * inv_len).min(1.0).max(-1.0);
    let ang = ratio.acos();
    if ux * vy - uy * vx < 0.0 { -ang } else { ang }
}

fn sample_elliptical_arc(
    ctx: SvgCtx,
    p0: (f32, f32),
    p1: (f32, f32),
    rx_in: f32,
    ry_in: f32,
    x_rot_deg: f32,
    large_arc: bool,
    sweep: bool,
) -> ([(f32, f32); 36], usize) {
    let mut out = [(0.0f32, 0.0f32); 36];
    let (x1, y1, x2, y2) = (f64::from(p0.0), f64::from(p0.1), f64::from(p1.0), f64::from(p1.1));
    if (x1 - x2).abs() < 1e-6 && (y1 - y2).abs() < 1e-6 {
        return (out, 0);
    }
    let mut rx = f64::from(rx_in.abs());
    let mut ry = f64::from(ry_in.abs());
    if rx < 1e-6 || ry < 1e-6 {
        out[0] = ctx.tx(p1.0, p1.1);
        return (out, 1);
    }
    let phi = f64::from(x_rot_deg).to_radians();
    let (sin_phi, cos_phi) = phi.sin_cos();
    let dx2 = (x1 - x2) * 0.5;
    let dy2 = (y1 - y2) * 0.5;
    let x1p = cos_phi * dx2 + sin_phi * dy2;
    let y1p = -sin_phi * dx2 + cos_phi * dy2;

    let lambda = (x1p * x1p) / (rx * rx) + (y1p * y1p) / (ry * ry);
    if lambda > 1.0 {
        let s = lambda.sqrt();
        rx *= s;
        ry *= s;
    }

    let rx2 = rx * rx;
    let ry2 = ry * ry;
    let x1p2 = x1p * x1p;
    let y1p2 = y1p * y1p;
    let denom = (rx2 * y1p2 + ry2 * x1p2).max(1e-12);
    let num = (rx2 * ry2 - rx2 * y1p2 - ry2 * x1p2).max(0.0);
    let factor = (num / denom).sqrt() * if large_arc == sweep { -1.0 } else { 1.0 };
    let cxp = factor * (rx * y1p) / ry;
    let cyp = factor * -(ry * x1p) / rx;

    let cx = cos_phi * cxp - sin_phi * cyp + (x1 + x2) * 0.5;
    let cy = sin_phi * cxp + cos_phi * cyp + (y1 + y2) * 0.5;

    let ux = (x1p - cxp) / rx;
    let uy = (y1p - cyp) / ry;
    let vx = (-x1p - cxp) / rx;
    let vy = (-y1p - cyp) / ry;

    let theta1 = svg_vec_angle(1.0, 0.0, ux, uy);
    let mut dtheta = svg_vec_angle(ux, uy, vx, vy);
    if !sweep && dtheta > 0.0 {
        dtheta -= core::f64::consts::TAU;
    } else if sweep && dtheta < 0.0 {
        dtheta += core::f64::consts::TAU;
    }

    let segs = ((dtheta.abs() / (core::f64::consts::PI / 16.0)).ceil() as usize).min(36).max(6);
    let inv_segs = 1.0 / (segs as f64);
    for (idx, slot) in out.iter_mut().take(segs).enumerate() {
        let t = theta1 + dtheta * ((idx + 1) as f64 * inv_segs);
        let (st, ct) = t.sin_cos();
        let ex = cx + cos_phi * (rx * ct) - sin_phi * (ry * st);
        let ey = cy + sin_phi * (rx * ct) + cos_phi * (ry * st);
        *slot = ctx.tx(ex as f32, ey as f32);
    }
    (out, segs)
}

pub(crate) fn parse_svg_paths(d: &str, ctx: SvgCtx) -> Vec<(Vec<(f32, f32)>, bool)> {
    let mut cur_scan = SvgPathCursor::new(d);
    let mut subpaths = Vec::new();
    let (mut pts, mut cur, mut start, mut closed) =
        (Vec::new(), (0.0f32, 0.0f32), (0.0f32, 0.0f32), false);
    let (mut last_cubic_ctrl, mut last_quad_ctrl) = (None::<(f32, f32)>, None::<(f32, f32)>);
    let mut cmd = 'M';

    while cur_scan.pos < cur_scan.bytes.len() {
        if let Some(new_cmd) = cur_scan.consume_cmd() {
            cmd = new_cmd;
            if cmd == 'Z' || cmd == 'z' {
                cur = start;
                pts.push(ctx.tx(cur.0, cur.1));
                closed = true;
                last_cubic_ctrl = None;
                last_quad_ctrl = None;
                continue;
            }
        } else if cur_scan.peek_cmd().is_none() && cur_scan.pos >= cur_scan.bytes.len() {
            break;
        }

        match cmd {
            'M' | 'L' | 'm' | 'l' => {
                let (Some(a), Some(b)) = (cur_scan.next_number(), cur_scan.next_number()) else {
                    break;
                };
                let is_move = cmd == 'M' || cmd == 'm';
                if is_move && !pts.is_empty() {
                    subpaths.push((core::mem::take(&mut pts), closed));
                    closed = false;
                }
                cur = if cmd.is_ascii_lowercase() { (cur.0 + a, cur.1 + b) } else { (a, b) };
                if is_move {
                    start = cur;
                    cmd = if cmd == 'm' { 'l' } else { 'L' };
                }
                pts.push(ctx.tx(cur.0, cur.1));
                last_cubic_ctrl = None;
                last_quad_ctrl = None;
            }
            'H' | 'h' | 'V' | 'v' => {
                let Some(a) = cur_scan.next_number() else { break };
                match cmd {
                    'H' => cur.0 = a,
                    'h' => cur.0 += a,
                    'V' => cur.1 = a,
                    _ => cur.1 += a,
                }
                pts.push(ctx.tx(cur.0, cur.1));
                last_cubic_ctrl = None;
                last_quad_ctrl = None;
            }
            'Q' | 'q' => {
                let (Some(x1), Some(y1), Some(x2), Some(y2)) = (
                    cur_scan.next_number(), cur_scan.next_number(),
                    cur_scan.next_number(), cur_scan.next_number(),
                ) else {
                    break;
                };
                let (p0, p1, p2) = if cmd == 'q' {
                    (cur, (cur.0 + x1, cur.1 + y1), (cur.0 + x2, cur.1 + y2))
                } else {
                    (cur, (x1, y1), (x2, y2))
                };
                pts.extend_from_slice(&sample_quad_bezier(ctx, p0, p1, p2));
                cur = p2;
                last_quad_ctrl = Some(p1);
                last_cubic_ctrl = None;
            }
            'T' | 't' => {
                let (Some(x2), Some(y2)) = (cur_scan.next_number(), cur_scan.next_number()) else {
                    break;
                };
                let p1 = match last_quad_ctrl {
                    Some(prev) => (2.0 * cur.0 - prev.0, 2.0 * cur.1 - prev.1),
                    None => cur,
                };
                let p2 = if cmd == 't' { (cur.0 + x2, cur.1 + y2) } else { (x2, y2) };
                pts.extend_from_slice(&sample_quad_bezier(ctx, cur, p1, p2));
                cur = p2;
                last_quad_ctrl = Some(p1);
                last_cubic_ctrl = None;
            }
            'C' | 'c' => {
                let (Some(x1), Some(y1), Some(x2), Some(y2), Some(x3), Some(y3)) = (
                    cur_scan.next_number(), cur_scan.next_number(), cur_scan.next_number(),
                    cur_scan.next_number(), cur_scan.next_number(), cur_scan.next_number(),
                ) else {
                    break;
                };
                let (p0, p1, p2, p3) = if cmd == 'c' {
                    (
                        cur,
                        (cur.0 + x1, cur.1 + y1),
                        (cur.0 + x2, cur.1 + y2),
                        (cur.0 + x3, cur.1 + y3),
                    )
                } else {
                    (cur, (x1, y1), (x2, y2), (x3, y3))
                };
                pts.extend_from_slice(&sample_cubic_bezier(ctx, p0, p1, p2, p3));
                cur = p3;
                last_cubic_ctrl = Some(p2);
                last_quad_ctrl = None;
            }
            'S' | 's' => {
                let (Some(x2), Some(y2), Some(x3), Some(y3)) = (
                    cur_scan.next_number(), cur_scan.next_number(),
                    cur_scan.next_number(), cur_scan.next_number(),
                ) else {
                    break;
                };
                let p1 = match last_cubic_ctrl {
                    Some(prev) => (2.0 * cur.0 - prev.0, 2.0 * cur.1 - prev.1),
                    None => cur,
                };
                let (p2, p3) = if cmd == 's' {
                    ((cur.0 + x2, cur.1 + y2), (cur.0 + x3, cur.1 + y3))
                } else {
                    ((x2, y2), (x3, y3))
                };
                pts.extend_from_slice(&sample_cubic_bezier(ctx, cur, p1, p2, p3));
                cur = p3;
                last_cubic_ctrl = Some(p2);
                last_quad_ctrl = None;
            }
            'A' | 'a' => {
                let (Some(rx), Some(ry), Some(rot), Some(lg), Some(sw), Some(ex), Some(ey)) = (
                    cur_scan.next_number(),
                    cur_scan.next_number(),
                    cur_scan.next_number(),
                    cur_scan.next_arc_flag(),
                    cur_scan.next_arc_flag(),
                    cur_scan.next_number(),
                    cur_scan.next_number(),
                ) else {
                    break;
                };
                let p2 = if cmd == 'a' { (cur.0 + ex, cur.1 + ey) } else { (ex, ey) };
                let (arc_pts, arc_len) = sample_elliptical_arc(ctx, cur, p2, rx, ry, rot, lg, sw);
                if let Some(slice) = arc_pts.get(..arc_len) {
                    pts.extend_from_slice(slice);
                }
                cur = p2;
                last_cubic_ctrl = None;
                last_quad_ctrl = None;
            }
            _ => break,
        }
    }
    if !pts.is_empty() {
        subpaths.push((pts, closed));
    }
    subpaths
}

pub(crate) fn inline_style_prop<'a>(doc: &'a Document, id: NodeId, prop: &str) -> Option<&'a str> {
    let style = doc.get_attr(id, "style")?;
    let mut found: Option<&str> = None;
    for decl in style.split(';') {
        let Some((k, v)) = decl.split_once(':') else { continue };
        if k.trim().eq_ignore_ascii_case(prop) {
            let vt = v.trim();
            if !vt.is_empty() {
                found = Some(vt);
            }
        }
    }
    found
}

pub(crate) fn svg_prop_str<'a>(doc: &'a Document, id: NodeId, prop: &str) -> Option<&'a str> {
    inline_style_prop(doc, id, prop)
        .or_else(|| doc.get_attr(id, prop).map(str::trim).filter(|s| !s.is_empty()))
}

pub(crate) fn is_svg_display_none(doc: &Document, id: NodeId) -> bool {
    svg_prop_str(doc, id, "display").is_some_and(|v| v.eq_ignore_ascii_case("none"))
}

pub(crate) fn is_svg_visibility_hidden(doc: &Document, id: NodeId) -> bool {
    svg_prop_str(doc, id, "visibility")
        .is_some_and(|v| v.eq_ignore_ascii_case("hidden") || v.eq_ignore_ascii_case("collapse"))
}

pub(crate) fn resolve_fill_rule(doc: &Document, id: NodeId, parent: FillRule) -> FillRule {
    match svg_prop_str(doc, id, "fill-rule") {
        Some(v) if v.eq_ignore_ascii_case("evenodd") => FillRule::EvenOdd,
        Some(v) if v.eq_ignore_ascii_case("nonzero") => FillRule::NonZero,
        _ => parent,
    }
}

pub(crate) fn resolve_text_anchor(
    doc: &Document,
    id: NodeId,
    parent: TextAnchor,
) -> TextAnchor {
    match svg_prop_str(doc, id, "text-anchor") {
        Some(v) if v.eq_ignore_ascii_case("middle") => TextAnchor::Middle,
        Some(v) if v.eq_ignore_ascii_case("end") => TextAnchor::End,
        Some(v) if v.eq_ignore_ascii_case("start") => TextAnchor::Start,
        _ => parent,
    }
}

pub(crate) fn resolve_dominant_baseline(
    doc: &Document,
    id: NodeId,
    parent: DominantBaseline,
) -> DominantBaseline {
    match svg_prop_str(doc, id, "dominant-baseline") {
        Some(v) if v.eq_ignore_ascii_case("central") => DominantBaseline::Central,
        Some(v) if v.eq_ignore_ascii_case("middle") => DominantBaseline::Middle,
        Some(v)
            if v.eq_ignore_ascii_case("hanging")
                || v.eq_ignore_ascii_case("text-before-edge") =>
        {
            DominantBaseline::Hanging
        }
        Some(v)
            if v.eq_ignore_ascii_case("auto")
                || v.eq_ignore_ascii_case("alphabetic") =>
        {
            DominantBaseline::Auto
        }
        _ => parent,
    }
}

pub(crate) fn resolve_svg_font_bold(doc: &Document, id: NodeId, parent: bool) -> bool {
    match svg_prop_str(doc, id, "font-weight") {
        Some(v) if v.eq_ignore_ascii_case("bold") || v.eq_ignore_ascii_case("bolder") => true,
        Some(v) if v.eq_ignore_ascii_case("normal") || v.eq_ignore_ascii_case("lighter") => false,
        Some(v) => v.trim().parse::<u32>().ok().map_or(parent, |n| n >= 600),
        None => parent,
    }
}

pub(crate) fn resolve_svg_font_size(doc: &Document, id: NodeId, parent: f32) -> f32 {
    let Some(raw) = svg_prop_str(doc, id, "font-size") else {
        return parent;
    };
    let t = raw.trim();
    let parsed = if let Some(num) = t.strip_suffix("pt").or_else(|| t.strip_suffix("PT")) {
        num.trim().parse::<f32>().ok().map(|v| v * (4.0 / 3.0))
    } else {
        let num = t.strip_suffix("px").or_else(|| t.strip_suffix("PX")).unwrap_or(t);
        num.trim().parse::<f32>().ok()
    };
    parsed.filter(|v| v.is_finite() && *v > 0.0).unwrap_or(parent)
}

pub(crate) fn resolve_opacity_f32(doc: &Document, id: NodeId, prop: &str, def: f32) -> f32 {
    svg_prop_str(doc, id, prop)
        .and_then(|v| v.parse::<f32>().ok())
        .filter(|v| v.is_finite())
        .map_or(def, |v| v.min(1.0).max(0.0))
}

pub(crate) fn scale_color_alpha(c: ColorRgba, alpha_scale: f32) -> ColorRgba {
    if alpha_scale >= 0.999 {
        return c;
    }
    let a = ((f32::from(c.a) * alpha_scale).round()).min(255.0).max(0.0) as u8;
    ColorRgba { r: c.r, g: c.g, b: c.b, a }
}

pub(crate) fn resolve_opacity_styled(
    doc: &Document,
    id: NodeId,
    is_fill: bool,
    st: Option<&StyleV2>,
    is_root: bool,
    def: f32,
) -> f32 {
    let (prop, bit) = if is_fill {
        ("fill-opacity", SVG_EXP_FILL_OP)
    } else {
        ("stroke-opacity", SVG_EXP_STROKE_OP)
    };
    if let Some(s) = st.filter(|s| (s.svg_explicit & bit) != 0) {
        return if is_fill { s.svg_fill_opacity } else { s.svg_stroke_opacity };
    }
    if svg_prop_str(doc, id, prop).is_some() {
        return resolve_opacity_f32(doc, id, prop, def);
    }
    if is_root {
        if let Some(s) = st {
            return if is_fill { s.svg_fill_opacity } else { s.svg_stroke_opacity };
        }
    }
    def
}

pub(crate) fn resolve_stroke_width_opt(
    doc: &Document,
    id: NodeId,
    st: Option<&StyleV2>,
    is_root: bool,
) -> Option<f32> {
    if let Some(s) = st.filter(|s| (s.svg_explicit & SVG_EXP_STROKE_W) != 0) {
        return Some(s.svg_stroke_width);
    }
    if svg_prop_str(doc, id, "stroke-width").is_some() {
        return Some(attr_f32(doc, id, "stroke-width", 1.0));
    }
    if is_root {
        return st.map(|s| s.svg_stroke_width);
    }
    None
}

pub(crate) fn css_paint_to_color(paint: SvgCssPaint, cur: ColorRgba) -> Option<Option<ColorRgba>> {
    match paint {
        SvgCssPaint::Unset => None,
        SvgCssPaint::None => Some(None),
        SvgCssPaint::CurrentColor => Some(Some(cur)),
        SvgCssPaint::Color(c) => Some(Some(c)),
    }
}

pub(crate) fn css_paint_override(
    doc: &Document,
    id: NodeId,
    attr: &str,
    cur: ColorRgba,
    st: Option<&StyleV2>,
    is_root: bool,
) -> Option<Option<ColorRgba>> {
    if inline_style_prop(doc, id, attr).is_some_and(|v| parse_url_ref(v).is_some()) {
        return None;
    }
    let is_fill = attr == "fill";
    let bit = if is_fill { SVG_EXP_FILL } else { SVG_EXP_STROKE };
    let eff_cur = st.map_or(cur, |s| s.color);
    if let Some(s) = st.filter(|s| (s.svg_explicit & bit) != 0) {
        let p = if is_fill { s.svg_fill } else { s.svg_stroke };
        return css_paint_to_color(p, eff_cur);
    }
    if doc.get_attr(id, attr).is_some() || inline_style_prop(doc, id, attr).is_some() {
        return None;
    }
    if is_root {
        if let Some(s) = st {
            let p = if is_fill { s.svg_fill } else { s.svg_stroke };
            return css_paint_to_color(p, eff_cur);
        }
    }
    None
}

pub(crate) fn resolve_paint_attr_styled(
    doc: &Document,
    id: NodeId,
    attr: &str,
    fb: Option<ColorRgba>,
    cur: ColorRgba,
    st: Option<&StyleV2>,
    is_root: bool,
) -> Option<ColorRgba> {
    let is_fill = attr == "fill";
    let eff_cur = st.map_or(cur, |s| s.color);
    let raw = if let Some(ov) = css_paint_override(doc, id, attr, eff_cur, st, is_root) {
        ov
    } else {
        match svg_prop_str(doc, id, attr) {
            Some(v) if v.eq_ignore_ascii_case("none") => return None,
            Some(v) if v.eq_ignore_ascii_case("currentcolor") => Some(eff_cur),
            Some(v) => parse_color(v).or(fb),
            None => fb,
        }
    };
    let op = resolve_opacity_styled(doc, id, is_fill, st, is_root, 1.0);
    raw.map(|c| scale_color_alpha(c, op))
}

pub(crate) fn attr_f32(doc: &Document, id: NodeId, name: &str, def: f32) -> f32 {
    svg_prop_str(doc, id, name)
        .and_then(|v| v.trim().trim_end_matches("px").parse::<f32>().ok())
        .filter(|v| v.is_finite())
        .unwrap_or(def)
}

pub(crate) fn parse_f32_list(raw: &str) -> Vec<f32> {
    let mut cur = SvgPathCursor::new(raw);
    let mut out = Vec::new();
    while let Some(v) = cur.next_number() {
        out.push(v);
    }
    out
}

pub(crate) fn mk_rect(x: f32, y: f32, w: f32, h: f32) -> RectU32 {
    RectU32 { x: to_u32(x), y: to_u32(y), w: to_u32(w), h: to_u32(h) }
}

pub(crate) fn parse_url_ref(raw: &str) -> Option<&str> {
    let t = raw.trim();
    let inner = t.strip_prefix("url(")?.strip_suffix(')')?.trim();
    let unquoted = inner
        .strip_prefix('\'')
        .and_then(|s| s.strip_suffix('\''))
        .or_else(|| inner.strip_prefix('"').and_then(|s| s.strip_suffix('"')))
        .unwrap_or(inner)
        .trim();
    unquoted.strip_prefix('#').filter(|s| !s.is_empty())
}

pub(crate) fn resolve_rect_radii(doc: &Document, id: NodeId, w: f32, h: f32) -> (f32, f32) {
    let rx_opt = svg_prop_str(doc, id, "rx")
        .and_then(|v| v.trim().trim_end_matches("px").parse::<f32>().ok())
        .filter(|v| v.is_finite() && *v >= 0.0);
    let ry_opt = svg_prop_str(doc, id, "ry")
        .and_then(|v| v.trim().trim_end_matches("px").parse::<f32>().ok())
        .filter(|v| v.is_finite() && *v >= 0.0);
    let (rx_raw, ry_raw) = match (rx_opt, ry_opt) {
        (Some(rx), Some(ry)) => (rx, ry),
        (Some(rx), None) => (rx, rx),
        (None, Some(ry)) => (ry, ry),
        (None, None) => (0.0, 0.0),
    };
    (rx_raw.min((w * 0.5).max(0.0)), ry_raw.min((h * 0.5).max(0.0)))
}

pub(crate) fn to_u32(v: f32) -> u32 {
    if !v.is_finite() || v <= 0.0 {
        0
    } else if v >= u32::MAX as f32 {
        u32::MAX
    } else {
        v as u32
    }
}
