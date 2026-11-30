//! SVG viewBox, attribute parsing, coordinate mapping, and path command parser.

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

pub fn parse_viewbox(raw: &str) -> Option<ViewBox> {
    let n = parse_f32_list(raw);
    let (min_x, min_y, width, height) = (*n.first()?, *n.get(1)?, *n.get(2)?, *n.get(3)?);
    (width > 0.0 && height > 0.0).then_some(ViewBox { min_x, min_y, width, height })
}

#[derive(Clone, Copy)]
#[repr(C, align(64))]
pub(crate) struct SvgCtx {
    pub(crate) vb: ViewBox,
    pub(crate) dst: RectU32,
    pub(crate) current_color: ColorRgba,
    pub(crate) fill: Option<ColorRgba>,
    pub(crate) stroke: Option<ColorRgba>,
    pub(crate) stroke_w: u32,
}

impl SvgCtx {
    pub(crate) fn sx(self, x: f32) -> f32 {
        self.dst.x as f32 + ((x - self.vb.min_x) / self.vb.width) * self.dst.w as f32
    }
    pub(crate) fn sy(self, y: f32) -> f32 {
        self.dst.y as f32 + ((y - self.vb.min_y) / self.vb.height) * self.dst.h as f32
    }
    pub(crate) fn sw(self, w: f32) -> f32 {
        (w / self.vb.width) * self.dst.w as f32
    }
    pub(crate) fn sh(self, h: f32) -> f32 {
        (h / self.vb.height) * self.dst.h as f32
    }
}

fn tokenize_svg_path(d: &str) -> Vec<String> {
    let (mut tokens, mut buf) = (Vec::new(), String::new());
    for ch in d.chars() {
        if ch.is_ascii_alphabetic() {
            if !buf.is_empty() { tokens.push(core::mem::take(&mut buf)); }
            tokens.push(ch.to_string());
        } else if ch == ',' || ch.is_ascii_whitespace() {
            if !buf.is_empty() { tokens.push(core::mem::take(&mut buf)); }
        } else if ch == '-' && !buf.is_empty() {
            tokens.push(core::mem::take(&mut buf));
            buf.push(ch);
        } else {
            buf.push(ch);
        }
    }
    if !buf.is_empty() { tokens.push(buf); }
    tokens
}

pub(crate) fn parse_svg_paths(d: &str, ctx: SvgCtx) -> Vec<(Vec<(f32, f32)>, bool)> {
    let tokens = tokenize_svg_path(d);
    let mut subpaths = Vec::new();
    let (mut pts, mut cur, mut start, mut closed) =
        (Vec::new(), (0.0f32, 0.0f32), (0.0f32, 0.0f32), false);
    let (mut idx, mut cmd) = (0usize, 'M');
    let num = |i: usize| -> Option<f32> { tokens.get(i).and_then(|s| s.parse::<f32>().ok()) };
    while let Some(tok) = tokens.get(idx) {
        if tok.len() == 1 && tok.chars().next().is_some_and(|c| c.is_ascii_alphabetic()) {
            cmd = tok.chars().next().unwrap_or('M');
            idx = idx.saturating_add(1);
            if cmd == 'Z' || cmd == 'z' {
                cur = start;
                pts.push((ctx.sx(cur.0), ctx.sy(cur.1)));
                closed = true;
                continue;
            }
        }
        match cmd {
            'M' | 'L' | 'm' | 'l' => {
                let (Some(a), Some(b)) = (num(idx), num(idx.saturating_add(1))) else { break };
                idx = idx.saturating_add(2);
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
                pts.push((ctx.sx(cur.0), ctx.sy(cur.1)));
            }
            'H' | 'h' | 'V' | 'v' => {
                let Some(a) = num(idx) else { break };
                idx = idx.saturating_add(1);
                match cmd {
                    'H' => cur.0 = a,
                    'h' => cur.0 += a,
                    'V' => cur.1 = a,
                    _ => cur.1 += a,
                }
                pts.push((ctx.sx(cur.0), ctx.sy(cur.1)));
            }
            'Q' | 'q' => {
                let (Some(x1), Some(y1), Some(x2), Some(y2)) = (
                    num(idx), num(idx.saturating_add(1)),
                    num(idx.saturating_add(2)), num(idx.saturating_add(3)),
                ) else { break };
                idx = idx.saturating_add(4);
                let (p0, p1, p2) = if cmd == 'q' {
                    (cur, (cur.0 + x1, cur.1 + y1), (cur.0 + x2, cur.1 + y2))
                } else {
                    (cur, (x1, y1), (x2, y2))
                };
                for step in 1..=4u32 {
                    let t = step as f32 * 0.25;
                    let mt = 1.0 - t;
                    let qx = mt * mt * p0.0 + 2.0 * mt * t * p1.0 + t * t * p2.0;
                    let qy = mt * mt * p0.1 + 2.0 * mt * t * p1.1 + t * t * p2.1;
                    pts.push((ctx.sx(qx), ctx.sy(qy)));
                }
                cur = p2;
            }
            'C' | 'c' => {
                let (Some(x1), Some(y1), Some(x2), Some(y2), Some(x3), Some(y3)) = (
                    num(idx), num(idx.saturating_add(1)), num(idx.saturating_add(2)),
                    num(idx.saturating_add(3)), num(idx.saturating_add(4)), num(idx.saturating_add(5)),
                ) else { break };
                idx = idx.saturating_add(6);
                let (p0, p1, p2, p3) = if cmd == 'c' {
                    (cur, (cur.0 + x1, cur.1 + y1), (cur.0 + x2, cur.1 + y2), (cur.0 + x3, cur.1 + y3))
                } else {
                    (cur, (x1, y1), (x2, y2), (x3, y3))
                };
                for step in 1..=4u32 {
                    let t = step as f32 * 0.25;
                    let mt = 1.0 - t;
                    let cx = mt * mt * mt * p0.0 + 3.0 * mt * mt * t * p1.0 + 3.0 * mt * t * t * p2.0 + t * t * t * p3.0;
                    let cy = mt * mt * mt * p0.1 + 3.0 * mt * mt * t * p1.1 + 3.0 * mt * t * t * p2.1 + t * t * t * p3.1;
                    pts.push((ctx.sx(cx), ctx.sy(cy)));
                }
                cur = p3;
            }
            'A' | 'a' => {
                let (Some(rx), Some(ry), Some(_rot), Some(_lg), Some(sw), Some(ex), Some(ey)) = (
                    num(idx), num(idx.saturating_add(1)), num(idx.saturating_add(2)),
                    num(idx.saturating_add(3)), num(idx.saturating_add(4)),
                    num(idx.saturating_add(5)), num(idx.saturating_add(6)),
                ) else { break };
                idx = idx.saturating_add(7);
                let p0 = cur;
                let p2 = if cmd == 'a' { (cur.0 + ex, cur.1 + ey) } else { (ex, ey) };
                let (dx, dy) = (p2.0 - p0.0, p2.1 - p0.1);
                let len = (dx * dx + dy * dy).sqrt().max(0.001);
                let bend = (rx.abs().min(ry.abs()) * 0.45).min(len * 0.65);
                let sign = if sw > 0.5 { 1.0 } else { -1.0 };
                let p1 = ((p0.0 + p2.0) * 0.5 - (dy / len) * bend * sign, (p0.1 + p2.1) * 0.5 + (dx / len) * bend * sign);
                for step in 1..=4u32 {
                    let t = step as f32 * 0.25;
                    let mt = 1.0 - t;
                    let qx = mt * mt * p0.0 + 2.0 * mt * t * p1.0 + t * t * p2.0;
                    let qy = mt * mt * p0.1 + 2.0 * mt * t * p1.1 + t * t * p2.1;
                    pts.push((ctx.sx(qx), ctx.sy(qy)));
                }
                cur = p2;
            }
            _ => idx = idx.saturating_add(1),
        }
    }
    if !pts.is_empty() { subpaths.push((pts, closed)); }
    subpaths
}

pub(crate) fn parse_rotate_attr(raw: &str) -> Option<(f32, f32, f32)> {
    let pos = raw.find("rotate(")?;
    let rest = raw.get(pos.saturating_add(7)..)?;
    let end = rest.find(')')?;
    let n = parse_f32_list(rest.get(..end)?);
    let deg = *n.first()?;
    Some((deg.to_radians(), n.get(1).copied().unwrap_or(0.0), n.get(2).copied().unwrap_or(0.0)))
}

pub(crate) fn resolve_paint_attr(
    doc: &Document,
    id: NodeId,
    attr: &str,
    fb: Option<ColorRgba>,
    cur: ColorRgba,
) -> Option<ColorRgba> {
    match doc.get_attr(id, attr) {
        Some(v) if v.trim().eq_ignore_ascii_case("none") => None,
        Some(v) if v.trim().eq_ignore_ascii_case("currentcolor") => Some(cur),
        Some(v) => parse_color(v).or(fb),
        None => fb,
    }
}

pub(crate) fn attr_f32(doc: &Document, id: NodeId, name: &str, def: f32) -> f32 {
    doc.get_attr(id, name)
        .and_then(|v| v.trim().trim_end_matches("px").parse::<f32>().ok())
        .unwrap_or(def)
}

pub(crate) fn parse_f32_list(raw: &str) -> Vec<f32> {
    raw.split(|c: char| c == ',' || c.is_ascii_whitespace())
        .filter_map(|s| s.parse::<f32>().ok())
        .collect()
}

pub(crate) fn mk_rect(x: f32, y: f32, w: f32, h: f32) -> RectU32 {
    RectU32 { x: to_u32(x), y: to_u32(y), w: to_u32(w), h: to_u32(h) }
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
