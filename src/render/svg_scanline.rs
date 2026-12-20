//! Premultiplied RGBA layer compositing, analytical SDF/SSAA scanlines, and stroke outlines.

use crate::render::svg_paint::{sample_paint_premul, PaintSource};
use crate::svg_parse::FillRule;

const MAX_RGBA_PIXELS: u32 = 16_777_216;

pub(crate) struct PremulLayer {
    pub(crate) w: u32,
    pub(crate) h: u32,
    pub(crate) px: Vec<[f32; 4]>,
}

impl PremulLayer {
    pub(crate) fn new(w: u32, h: u32) -> Option<Self> {
        let total = w.checked_mul(h)?;
        if w == 0 || h == 0 || total > MAX_RGBA_PIXELS {
            return None;
        }
        Some(Self { w, h, px: vec![[0.0; 4]; total as usize] })
    }

    #[inline]
    pub(crate) fn blend_at(&mut self, idx: usize, src: [f32; 4], cov: f32) {
        let c = cov.min(1.0).max(0.0);
        if c <= 0.0 || src[3] <= 0.0 {
            return;
        }
        let sa = src[3] * c;
        let inv = 1.0 - sa;
        let d = &mut self.px[idx];
        d[0] = src[0] * c + d[0] * inv;
        d[1] = src[1] * c + d[1] * inv;
        d[2] = src[2] * c + d[2] * inv;
        d[3] = sa + d[3] * inv;
    }

    pub(crate) fn composite_over(&mut self, src: &Self, opacity: f32, clip: Option<&[f32]>) {
        let op = opacity.min(1.0).max(0.0);
        if op <= 0.0 {
            return;
        }
        for (i, d) in self.px.iter_mut().enumerate() {
            let s = src.px[i];
            if s[3] <= 0.0 {
                continue;
            }
            let c = clip.map_or(1.0, |m| m[i]);
            let k = op * c;
            if k <= 0.0 {
                continue;
            }
            let sa = s[3] * k;
            let inv = 1.0 - sa;
            d[0] = s[0] * k + d[0] * inv;
            d[1] = s[1] * k + d[1] * inv;
            d[2] = s[2] * k + d[2] * inv;
            d[3] = sa + d[3] * inv;
        }
    }

    pub(crate) fn to_straight_rgba(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(self.px.len().saturating_mul(4));
        for &p in &self.px {
            let a = (p[3] * 255.0).round().min(255.0).max(0.0) as u8;
            if a == 0 {
                out.extend_from_slice(&[0, 0, 0, 0]);
            } else {
                let inv_a = 1.0 / p[3].max(1e-6);
                let r = ((p[0] * inv_a) * 255.0).round().min(255.0).max(0.0) as u8;
                let g = ((p[1] * inv_a) * 255.0).round().min(255.0).max(0.0) as u8;
                let b = ((p[2] * inv_a) * 255.0).round().min(255.0).max(0.0) as u8;
                out.extend_from_slice(&[r, g, b, a]);
            }
        }
        out
    }
}

pub(crate) fn paint_axis_rect_fill(
    layer: &mut PremulLayer,
    x0: f32,
    y0: f32,
    x1: f32,
    y1: f32,
    src: &PaintSource,
    inv_w: [f32; 6],
    local_bbox: (f32, f32, f32, f32),
    clip: Option<&[f32]>,
) {
    let px0 = (x0.floor() as i32).max(0) as u32;
    let py0 = (y0.floor() as i32).max(0) as u32;
    let px1 = (x1.ceil() as i32).min(layer.w as i32).max(0) as u32;
    let py1 = (y1.ceil() as i32).min(layer.h as i32).max(0) as u32;
    for py in py0..py1 {
        let fy0 = py as f32;
        let cy = (y1.min(fy0 + 1.0) - y0.max(fy0)).max(0.0);
        if cy <= 0.0 {
            continue;
        }
        let row = (py as usize).saturating_mul(layer.w as usize);
        for px in px0..px1 {
            let fx0 = px as f32;
            let cx = (x1.min(fx0 + 1.0) - x0.max(fx0)).max(0.0);
            let cov = cx * cy;
            if cov <= 0.0 {
                continue;
            }
            let idx = row.saturating_add(px as usize);
            let c_eff = cov * clip.map_or(1.0, |m| m[idx]);
            if c_eff > 0.0 {
                let pm = sample_paint_premul(src, fx0 + 0.5, fy0 + 0.5, inv_w, local_bbox);
                layer.blend_at(idx, pm, c_eff);
            }
        }
    }
}

pub(crate) fn paint_axis_rect_stroke(
    layer: &mut PremulLayer,
    x0: f32,
    y0: f32,
    x1: f32,
    y1: f32,
    sw: f32,
    src: &PaintSource,
    inv_w: [f32; 6],
    local_bbox: (f32, f32, f32, f32),
    clip: Option<&[f32]>,
) {
    let h = sw * 0.5;
    let (ox0, oy0, ox1, oy1) = (x0 - h, y0 - h, x1 + h, y1 + h);
    let (ix0, iy0, ix1, iy1) = (x0 + h, y0 + h, x1 - h, y1 - h);
    let has_hole = ix1 > ix0 && iy1 > iy0;
    let px0 = (ox0.floor() as i32).max(0) as u32;
    let py0 = (oy0.floor() as i32).max(0) as u32;
    let px1 = (ox1.ceil() as i32).min(layer.w as i32).max(0) as u32;
    let py1 = (oy1.ceil() as i32).min(layer.h as i32).max(0) as u32;
    for py in py0..py1 {
        let fy0 = py as f32;
        let ocy = (oy1.min(fy0 + 1.0) - oy0.max(fy0)).max(0.0);
        if ocy <= 0.0 {
            continue;
        }
        let icy = if has_hole { (iy1.min(fy0 + 1.0) - iy0.max(fy0)).max(0.0) } else { 0.0 };
        let row = (py as usize).saturating_mul(layer.w as usize);
        for px in px0..px1 {
            let fx0 = px as f32;
            let ocx = (ox1.min(fx0 + 1.0) - ox0.max(fx0)).max(0.0);
            let outer_cov = ocx * ocy;
            let inner_cov = if icy > 0.0 {
                (ix1.min(fx0 + 1.0) - ix0.max(fx0)).max(0.0) * icy
            } else {
                0.0
            };
            let cov = (outer_cov - inner_cov).max(0.0);
            if cov <= 0.0 {
                continue;
            }
            let idx = row.saturating_add(px as usize);
            let c_eff = cov * clip.map_or(1.0, |m| m[idx]);
            if c_eff > 0.0 {
                let pm = sample_paint_premul(src, fx0 + 0.5, fy0 + 0.5, inv_w, local_bbox);
                layer.blend_at(idx, pm, c_eff);
            }
        }
    }
}

pub(crate) fn paint_circle_aa(
    layer: &mut PremulLayer,
    cx: f32,
    cy: f32,
    r: f32,
    stroke_w: Option<f32>,
    src: &PaintSource,
    inv_w: [f32; 6],
    local_bbox: (f32, f32, f32, f32),
    clip: Option<&[f32]>,
) {
    let half_sw = stroke_w.map_or(0.0, |w| w * 0.5);
    let max_r = r + half_sw + 1.0;
    let px0 = ((cx - max_r).floor() as i32).max(0) as u32;
    let py0 = ((cy - max_r).floor() as i32).max(0) as u32;
    let px1 = ((cx + max_r).ceil() as i32).min(layer.w as i32).max(0) as u32;
    let py1 = ((cy + max_r).ceil() as i32).min(layer.h as i32).max(0) as u32;
    for py in py0..py1 {
        let fpy = py as f32 + 0.5;
        let dy = fpy - cy;
        let row = (py as usize).saturating_mul(layer.w as usize);
        for px in px0..px1 {
            let fpx = px as f32 + 0.5;
            let dx = fpx - cx;
            let d = (dx * dx + dy * dy).sqrt();
            let cov = match stroke_w {
                None => (r + 0.5 - d).min(1.0).max(0.0),
                Some(sw) => {
                    let outer = (r + sw * 0.5 + 0.5 - d).min(1.0).max(0.0);
                    let inner_r = r - sw * 0.5;
                    let inner = if inner_r > 0.0 {
                        (inner_r + 0.5 - d).min(1.0).max(0.0)
                    } else {
                        0.0
                    };
                    (outer - inner).max(0.0)
                }
            };
            if cov <= 0.0 {
                continue;
            }
            let idx = row.saturating_add(px as usize);
            let c_eff = cov * clip.map_or(1.0, |m| m[idx]);
            if c_eff > 0.0 {
                let pm = sample_paint_premul(src, fpx, fpy, inv_w, local_bbox);
                layer.blend_at(idx, pm, c_eff);
            }
        }
    }
}

fn raster_subpaths_bbox(
    subpaths: &[Vec<(f32, f32)>],
    w: u32,
    h: u32,
) -> Option<(u32, u32, u32, u32)> {
    let mut min_x = f32::INFINITY;
    let mut max_x = f32::NEG_INFINITY;
    let mut min_y = f32::INFINITY;
    let mut max_y = f32::NEG_INFINITY;
    for pts in subpaths {
        if pts.len() < 3 {
            continue;
        }
        for &(px, py) in pts {
            min_x = min_x.min(px);
            max_x = max_x.max(px);
            min_y = min_y.min(py);
            max_y = max_y.max(py);
        }
    }
    if !min_x.is_finite() {
        return None;
    }
    let x0 = (min_x.floor() as i32).max(0) as u32;
    let y0 = (min_y.floor() as i32).max(0) as u32;
    let x1 = (max_x.ceil() as i32).min(w as i32).max(0) as u32;
    let y1 = (max_y.ceil() as i32).min(h as i32).max(0) as u32;
    (x1 > x0 && y1 > y0).then_some((x0, y0, x1, y1))
}

fn scanline_row_spans(
    subpaths: &[Vec<(f32, f32)>],
    fill_rule: FillRule,
    fy: f32,
    crossings: &mut Vec<(f32, i8)>,
    spans: &mut Vec<(f32, f32)>,
) {
    crossings.clear();
    spans.clear();
    for pts in subpaths {
        if pts.len() < 3 {
            continue;
        }
        for idx in 0..pts.len() {
            let nxt = if idx + 1 < pts.len() { idx + 1 } else { 0 };
            let (ax, ay) = pts[idx];
            let (bx, by) = pts[nxt];
            let (up, down) = (ay <= fy && by > fy, by <= fy && ay > fy);
            if up || down {
                let dy = by - ay;
                if dy.abs() > 1e-12 {
                    let x = ax + ((fy - ay) / dy) * (bx - ax);
                    crossings.push((x, if up { 1 } else { -1 }));
                }
            }
        }
    }
    crate::util_sort::sort_stable_by(crossings, |a, b| a.0.total_cmp(&b.0));
    match fill_rule {
        FillRule::EvenOdd => {
            for pair in crossings.chunks_exact(2) {
                if pair[1].0 > pair[0].0 {
                    spans.push((pair[0].0, pair[1].0));
                }
            }
        }
        FillRule::NonZero => {
            let mut winding = 0i32;
            let mut start = 0.0f32;
            for &(x, dir) in crossings.iter() {
                let prev = winding;
                winding = winding.saturating_add(i32::from(dir));
                if prev == 0 && winding != 0 {
                    start = x;
                } else if prev != 0 && winding == 0 && x > start {
                    spans.push((start, x));
                }
            }
        }
    }
}

fn add_span_cov(row_cov: &mut [f32], x0: u32, x1: u32, lx: f32, rx: f32, weight: f32) {
    let px0 = (lx.floor() as i32).max(x0 as i32) as u32;
    let px1 = (rx.ceil() as i32).min(x1 as i32).max(x0 as i32) as u32;
    for px in px0..px1 {
        let fx = px as f32;
        let overlap = (rx.min(fx + 1.0) - lx.max(fx)).max(0.0);
        let slot = &mut row_cov[(px - x0) as usize];
        *slot = (*slot + overlap * weight).min(1.0);
    }
}

fn eval_subpaths_cov(
    subpaths: &[Vec<(f32, f32)>],
    fill_rule: FillRule,
    w: u32,
    h: u32,
    mut on_row: impl FnMut(u32, u32, &[f32]),
) {
    let Some((x0, y0, x1, y1)) = raster_subpaths_bbox(subpaths, w, h) else {
        return;
    };
    let bw = (x1 - x0) as usize;
    let mut row_cov = vec![0.0f32; bw];
    let mut crossings = Vec::new();
    let mut spans = Vec::new();
    for py in y0..y1 {
        row_cov.fill(0.0);
        for sub in 0..4 {
            let fy = py as f32 + (sub as f32 + 0.5) * 0.25;
            scanline_row_spans(subpaths, fill_rule, fy, &mut crossings, &mut spans);
            for &(lx, rx) in &spans {
                add_span_cov(&mut row_cov, x0, x1, lx, rx, 0.25);
            }
        }
        on_row(py, x0, &row_cov);
    }
}

pub(crate) fn paint_subpaths(
    layer: &mut PremulLayer,
    subpaths: &[Vec<(f32, f32)>],
    fill_rule: FillRule,
    src: &PaintSource,
    inv_w: [f32; 6],
    local_bbox: (f32, f32, f32, f32),
    clip: Option<&[f32]>,
) {
    let lw = layer.w;
    let lh = layer.h;
    eval_subpaths_cov(subpaths, fill_rule, lw, lh, |py, x0, row_cov| {
        let fpy = py as f32 + 0.5;
        let row_idx = (py as usize).saturating_mul(lw as usize);
        for (dx, &cov) in row_cov.iter().enumerate() {
            if cov <= 0.0 {
                continue;
            }
            let px = x0 as usize + dx;
            let idx = row_idx.saturating_add(px);
            let c_eff = cov * clip.map_or(1.0, |m| m[idx]);
            if c_eff > 0.0 {
                let pm = sample_paint_premul(src, px as f32 + 0.5, fpy, inv_w, local_bbox);
                layer.blend_at(idx, pm, c_eff);
            }
        }
    });
}

pub(crate) fn accumulate_mask_subpaths(
    subpaths: &[Vec<(f32, f32)>],
    fill_rule: FillRule,
    mask: &mut [f32],
    w: u32,
    h: u32,
) {
    eval_subpaths_cov(subpaths, fill_rule, w, h, |py, x0, row_cov| {
        let row_idx = (py as usize).saturating_mul(w as usize);
        for (dx, &cov) in row_cov.iter().enumerate() {
            if cov > 0.0 {
                let idx = row_idx.saturating_add(x0 as usize + dx);
                mask[idx] = mask[idx].max(cov);
            }
        }
    });
}

fn ensure_ccw(mut poly: Vec<(f32, f32)>) -> Vec<(f32, f32)> {
    let mut area2 = 0.0f32;
    for i in 0..poly.len() {
        let j = if i + 1 < poly.len() { i + 1 } else { 0 };
        area2 += poly[i].0 * poly[j].1 - poly[j].0 * poly[i].1;
    }
    if area2 < 0.0 {
        poly.reverse();
    }
    poly
}

pub(crate) fn build_stroke_polys(
    subs: &[(Vec<(f32, f32)>, bool)],
    stroke_w: f32,
) -> Vec<Vec<(f32, f32)>> {
    let half = stroke_w * 0.5;
    if half <= 0.0 {
        return Vec::new();
    }
    let mut out = Vec::new();
    for (raw_pts, closed) in subs {
        let mut pts: Vec<(f32, f32)> = Vec::with_capacity(raw_pts.len());
        for &p in raw_pts {
            if pts.last().is_none_or(|&q| (p.0 - q.0).abs() + (p.1 - q.1).abs() > 1e-3) {
                pts.push(p);
            }
        }
        if *closed && pts.len() >= 2 {
            if let (Some(&first), Some(&last)) = (pts.first(), pts.last()) {
                if (first.0 - last.0).abs() + (first.1 - last.1).abs() <= 1e-3 {
                    pts.pop();
                }
            }
        }
        if pts.len() < 2 {
            continue;
        }
        let seg_count = if *closed { pts.len() } else { pts.len() - 1 };
        let mut segs: Vec<((f32, f32), (f32, f32), (f32, f32))> = Vec::with_capacity(seg_count);
        for i in 0..seg_count {
            let a = pts[i];
            let b = pts[(i + 1) % pts.len()];
            let dx = b.0 - a.0;
            let dy = b.1 - a.1;
            let len = (dx * dx + dy * dy).sqrt();
            if len <= 1e-5 {
                continue;
            }
            let n = (-dy / len, dx / len);
            out.push(ensure_ccw(vec![
                (a.0 + n.0 * half, a.1 + n.1 * half),
                (b.0 + n.0 * half, b.1 + n.1 * half),
                (b.0 - n.0 * half, b.1 - n.1 * half),
                (a.0 - n.0 * half, a.1 - n.1 * half),
            ]));
            segs.push((a, b, n));
        }
        if segs.len() < 2 {
            continue;
        }
        let join_count = if *closed { segs.len() } else { segs.len() - 1 };
        for i in 0..join_count {
            let (_, v, n0) = segs[i];
            let (_, _, n1) = segs[(i + 1) % segs.len()];
            let u0 = (n0.1, -n0.0);
            let u1 = (n1.1, -n1.0);
            let cross = u0.0 * u1.1 - u0.1 * u1.0;
            if cross.abs() <= 1e-4 {
                continue;
            }
            let side = if cross > 0.0 { -1.0 } else { 1.0 };
            let p_a = (v.0 + n0.0 * (side * half), v.1 + n0.1 * (side * half));
            let p_b = (v.0 + n1.0 * (side * half), v.1 + n1.1 * (side * half));
            let dot = n0.0 * n1.0 + n0.1 * n1.1;
            let miter_denom = ((1.0 + dot) * 0.5).max(0.0);
            if miter_denom > 0.0625 {
                let bx = (n0.0 + n1.0) * side;
                let by = (n0.1 + n1.1) * side;
                let blen2 = bx * bx + by * by;
                if blen2 > 1e-6 {
                    let scale = half / miter_denom.sqrt();
                    let blen = blen2.sqrt();
                    let m_pt = (v.0 + bx / blen * scale, v.1 + by / blen * scale);
                    out.push(ensure_ccw(vec![v, p_a, m_pt, p_b]));
                    continue;
                }
            }
            out.push(ensure_ccw(vec![v, p_a, p_b]));
        }
    }
    out
}
