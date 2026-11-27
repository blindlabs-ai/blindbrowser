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
pub(crate) struct SvgCtx {
    pub(crate) vb: ViewBox,
    pub(crate) dst: RectU32,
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

pub(crate) fn parse_svg_path(d: &str, ctx: SvgCtx) -> (Vec<(f32, f32)>, bool) {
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
    if !buf.is_empty() {
        tokens.push(buf);
    }
    let (mut pts, mut cur, mut start, mut closed) =
        (Vec::new(), (0.0f32, 0.0f32), (0.0f32, 0.0f32), false);
    let (mut idx, mut cmd) = (0usize, 'M');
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
                let Some(a) = tokens.get(idx).and_then(|s| s.parse::<f32>().ok()) else { break };
                let Some(b) = tokens.get(idx.saturating_add(1)).and_then(|s| s.parse::<f32>().ok()) else { break };
                idx = idx.saturating_add(2);
                cur = if cmd.is_ascii_lowercase() { (cur.0 + a, cur.1 + b) } else { (a, b) };
                if cmd == 'M' || cmd == 'm' {
                    start = cur;
                    cmd = if cmd == 'm' { 'l' } else { 'L' };
                }
                pts.push((ctx.sx(cur.0), ctx.sy(cur.1)));
            }
            'H' | 'h' | 'V' | 'v' => {
                let Some(a) = tokens.get(idx).and_then(|s| s.parse::<f32>().ok()) else { break };
                idx = idx.saturating_add(1);
                match cmd {
                    'H' => cur.0 = a,
                    'h' => cur.0 += a,
                    'V' => cur.1 = a,
                    _ => cur.1 += a,
                }
                pts.push((ctx.sx(cur.0), ctx.sy(cur.1)));
            }
            _ => idx = idx.saturating_add(1),
        }
    }
    (pts, closed)
}

pub(crate) fn resolve_paint_attr(
    doc: &Document,
    id: NodeId,
    attr: &str,
    fb: Option<ColorRgba>,
) -> Option<ColorRgba> {
    match doc.get_attr(id, attr) {
        Some(v) if v.trim().eq_ignore_ascii_case("none") => None,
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
