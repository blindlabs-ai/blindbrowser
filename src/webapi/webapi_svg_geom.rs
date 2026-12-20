//! W3C SVG 2 geometry and text metrics (`getBBox`, `getComputedTextLength`,
//! `getTotalLength`, `getPointAtLength`), reusing `svg_parse` and `css_text`.

use std::f64::consts::PI;

use crate::css_layout::{ColorRgba, RectU32};
use crate::css_text::text_width_px;
use crate::html_dom::{Document, NodeId, NodeKind};
use crate::nanbox::JsWord;
use crate::reg_vm::RegVm;
use crate::svg_parse::{
    apply_affine, attr_f32, inline_style_prop, is_svg_display_none, mul_affine, parse_f32_list,
    parse_svg_paths, parse_svg_transform, resolve_svg_font_bold, resolve_svg_font_size,
    svg_prop_str, FillRule, PreserveAspectRatio, SvgCtx, ViewBox, AFFINE_IDENTITY,
};
use crate::zero_js_ast::JsTrap;

use super::webapi_geom::make_dom_rect_obj;

const DEFAULT_SVG_FONT_SIZE: f64 = 16.0;
const SVG_LINE_HEIGHT_FACTOR: f64 = 1.2;
const FO_LINE_HEIGHT_FACTOR: f64 = 1.3;
const SVG_ASCENT_FACTOR: f64 = 0.8;
const MAX_SVG_DEPTH: usize = 32;
const ELLIPSE_ARC_SEGS: usize = 64;
const TEXT_MEASURE_SCALE: u32 = 100;
const TEXT_MEASURE_CHUNK_BYTES: usize = 4096;

#[derive(Clone, Copy)]
struct Bounds {
    min_x: f64,
    min_y: f64,
    max_x: f64,
    max_y: f64,
}

impl Bounds {
    fn empty() -> Self {
        Self {
            min_x: f64::INFINITY,
            min_y: f64::INFINITY,
            max_x: f64::NEG_INFINITY,
            max_y: f64::NEG_INFINITY,
        }
    }

    fn is_valid(self) -> bool {
        self.min_x.is_finite()
            && self.min_y.is_finite()
            && self.max_x.is_finite()
            && self.max_y.is_finite()
    }

    fn push_pt(&mut self, x: f64, y: f64) {
        if x.is_finite() && y.is_finite() {
            if x < self.min_x {
                self.min_x = x;
            }
            if y < self.min_y {
                self.min_y = y;
            }
            if x > self.max_x {
                self.max_x = x;
            }
            if y > self.max_y {
                self.max_y = y;
            }
        }
    }

    fn push_tx_pt(&mut self, m: [f32; 6], x: f64, y: f64) {
        let (tx, ty) = apply_affine(m, x as f32, y as f32);
        self.push_pt(f64::from(tx), f64::from(ty));
    }

    fn push_rect(&mut self, m: [f32; 6], x: f64, y: f64, w: f64, h: f64) {
        self.push_tx_pt(m, x, y);
        self.push_tx_pt(m, x + w, y);
        self.push_tx_pt(m, x, y + h);
        self.push_tx_pt(m, x + w, y + h);
    }

    fn union_with(&mut self, other: Self) {
        if other.is_valid() {
            self.push_pt(other.min_x, other.min_y);
            self.push_pt(other.max_x, other.max_y);
        }
    }

    fn to_xywh(self) -> (f64, f64, f64, f64) {
        if self.is_valid() {
            (
                self.min_x,
                self.min_y,
                (self.max_x - self.min_x).max(0.0),
                (self.max_y - self.min_y).max(0.0),
            )
        } else {
            (0.0, 0.0, 0.0, 0.0)
        }
    }
}

fn identity_svg_ctx(transform: [f32; 6]) -> SvgCtx {
    SvgCtx::with_viewbox(
        ViewBox { min_x: 0.0, min_y: 0.0, width: 1.0, height: 1.0 },
        RectU32 { x: 0, y: 0, w: 1, h: 1 },
        (0.0, 0.0, 1.0, 1.0),
        PreserveAspectRatio::default(),
        transform,
        ColorRgba::BLACK,
        None,
        None,
        1.0,
        FillRule::NonZero,
        1.0,
    )
}

fn has_svg_ancestor(doc: &Document, start: NodeId) -> bool {
    std::iter::successors(doc.node(start).and_then(|n| n.parent), |&nid| {
        doc.node(nid).and_then(|n| n.parent)
    })
    .take(MAX_SVG_DEPTH)
    .any(|nid| doc.element(nid).is_some_and(|e| e.tag.eq_ignore_ascii_case("svg")))
}

fn has_foreign_object_ancestor(doc: &Document, start: NodeId) -> bool {
    for nid in std::iter::successors(doc.node(start).and_then(|n| n.parent), |&n| {
        doc.node(n).and_then(|nd| nd.parent)
    })
    .take(MAX_SVG_DEPTH)
    {
        if let Some(el) = doc.element(nid) {
            if el.tag.eq_ignore_ascii_case("svg") {
                return false;
            }
            if el.tag.eq_ignore_ascii_case("foreignobject") {
                return true;
            }
        }
    }
    false
}

fn is_html_block_tag(low_tag: &str) -> bool {
    matches!(
        low_tag,
        "div"
            | "p"
            | "li"
            | "h1"
            | "h2"
            | "h3"
            | "h4"
            | "h5"
            | "h6"
            | "tr"
            | "pre"
            | "blockquote"
            | "section"
            | "article"
            | "header"
            | "footer"
    )
}

fn is_svg_graphics_tag(doc: &Document, id: NodeId, tag: &str) -> bool {
    if tag.eq_ignore_ascii_case("a") {
        return has_svg_ancestor(doc, id);
    }
    matches!(
        tag.to_ascii_lowercase().as_str(),
        "svg"
            | "g"
            | "path"
            | "rect"
            | "circle"
            | "ellipse"
            | "line"
            | "polyline"
            | "polygon"
            | "text"
            | "tspan"
            | "textpath"
            | "foreignobject"
            | "use"
            | "image"
            | "switch"
            | "symbol"
    )
}

fn is_svg_geometry_tag(tag: &str) -> bool {
    matches!(
        tag.to_ascii_lowercase().as_str(),
        "path" | "rect" | "circle" | "ellipse" | "line" | "polyline" | "polygon"
    )
}

fn is_svg_text_content_tag(tag: &str) -> bool {
    matches!(tag.to_ascii_lowercase().as_str(), "text" | "tspan" | "textpath")
}

fn is_non_rendered_svg_tag(low_tag: &str) -> bool {
    matches!(
        low_tag,
        "defs"
            | "style"
            | "title"
            | "desc"
            | "metadata"
            | "clippath"
            | "mask"
            | "marker"
            | "lineargradient"
            | "radialgradient"
            | "pattern"
            | "filter"
            | "script"
    )
}

fn attr_f64(doc: &Document, id: NodeId, name: &str, def: f64) -> f64 {
    f64::from(attr_f32(doc, id, name, def as f32))
}

fn resolve_font_size_full(doc: &Document, id: NodeId, parent: f64) -> f64 {
    if let Some(raw) = svg_prop_str(doc, id, "font-size") {
        let t = raw.trim();
        let lower = t.to_ascii_lowercase();
        let rel = if let Some(num) = lower.strip_suffix("rem") {
            num.trim().parse::<f64>().ok().map(|v| v * DEFAULT_SVG_FONT_SIZE)
        } else if let Some(num) = lower.strip_suffix("em") {
            num.trim().parse::<f64>().ok().map(|v| v * parent)
        } else if let Some(num) = lower.strip_suffix('%') {
            num.trim().parse::<f64>().ok().map(|v| v * 0.01 * parent)
        } else {
            None
        };
        if let Some(v) = rel.filter(|v| v.is_finite() && *v > 0.0) {
            return v;
        }
    }
    f64::from(resolve_svg_font_size(doc, id, parent as f32))
}

fn inherited_text_style(doc: &Document, id: NodeId) -> (f64, bool) {
    let mut chain = Vec::new();
    let mut cur = Some(id);
    for _ in 0..MAX_SVG_DEPTH {
        let Some(nid) = cur else { break };
        if doc.element(nid).is_none() {
            break;
        }
        chain.push(nid);
        cur = doc.node(nid).and_then(|n| n.parent);
    }
    let mut fs = DEFAULT_SVG_FONT_SIZE;
    let mut bold = false;
    for nid in chain.into_iter().rev() {
        fs = resolve_font_size_full(doc, nid, fs);
        bold = resolve_svg_font_bold(doc, nid, bold);
    }
    (fs, bold)
}

fn measure_str_width(text: &str, font_size: f64, bold: bool) -> f64 {
    if text.is_empty() || !font_size.is_finite() || font_size <= 0.0 {
        return 0.0;
    }
    let mut total_px = 0.0;
    let mut rest = text;
    while !rest.is_empty() {
        let split = if rest.len() <= TEXT_MEASURE_CHUNK_BYTES {
            rest.len()
        } else {
            let mut idx = TEXT_MEASURE_CHUNK_BYTES;
            while idx > 0 && !rest.is_char_boundary(idx) {
                idx -= 1;
            }
            if idx == 0 {
                rest.chars().next().map_or(rest.len(), char::len_utf8)
            } else {
                idx
            }
        };
        let (head, tail) = rest.split_at(split);
        total_px += f64::from(text_width_px(head, TEXT_MEASURE_SCALE, bold));
        rest = tail;
    }
    total_px * (font_size / f64::from(TEXT_MEASURE_SCALE))
}

struct TextAccum {
    cur_w: f64,
    max_w: f64,
    breaks: usize,
    has_text: bool,
    html_breaks: bool,
    pending_break: bool,
}

impl TextAccum {
    fn new(html_breaks: bool) -> Self {
        Self {
            cur_w: 0.0,
            max_w: 0.0,
            breaks: 0,
            has_text: false,
            html_breaks,
            pending_break: false,
        }
    }

    fn break_line(&mut self) {
        if self.cur_w > self.max_w {
            self.max_w = self.cur_w;
        }
        self.cur_w = 0.0;
        self.breaks = self.breaks.saturating_add(1);
    }

    fn push_text(&mut self, s: &str, fs: f64, bold: bool) {
        if self.html_breaks {
            let mut first = true;
            let had_line = self.cur_w > 0.0;
            let lead_sp = !self.pending_break && had_line && s.starts_with(char::is_whitespace);
            for tok in s.split_whitespace() {
                if self.pending_break && self.has_text {
                    self.break_line();
                    self.pending_break = false;
                } else if !first || lead_sp {
                    self.cur_w += measure_str_width(" ", fs, bold);
                }
                self.pending_break = false;
                self.has_text = true;
                self.cur_w += measure_str_width(tok, fs, bold);
                first = false;
            }
            return;
        }
        for (idx, seg) in s.split('\n').enumerate() {
            if idx > 0 {
                self.break_line();
            }
            if !seg.is_empty() {
                self.has_text = true;
                self.cur_w += measure_str_width(seg, fs, bold);
            }
        }
    }

    fn walk(&mut self, doc: &Document, id: NodeId, fs: f64, bold: bool, depth: usize) {
        if depth > MAX_SVG_DEPTH {
            return;
        }
        let Some(node) = doc.node(id) else { return };
        for &cid in &node.children {
            let Some(child) = doc.node(cid) else { continue };
            match &child.kind {
                NodeKind::Text(txt) => self.push_text(txt, fs, bold),
                NodeKind::Element(el) => {
                    let low = el.tag.to_ascii_lowercase();
                    if self.html_breaks
                        && (is_non_rendered_svg_tag(&low)
                            || is_svg_display_none(doc, cid)
                            || doc.has_attr(cid, "hidden"))
                    {
                        continue;
                    }
                    if self.html_breaks && low == "br" {
                        self.break_line();
                        self.pending_break = false;
                        continue;
                    }
                    let cfs = resolve_font_size_full(doc, cid, fs);
                    let cbold = resolve_svg_font_bold(doc, cid, bold);
                    let is_html_blk = self.html_breaks && is_html_block_tag(&low);
                    if is_html_blk {
                        if self.has_text && self.cur_w > 0.0 {
                            self.pending_break = true;
                        }
                    } else if !self.html_breaks
                        && low == "tspan"
                        && self.has_text
                        && (svg_prop_str(doc, cid, "dy")
                            .is_some_and(|_| attr_f64(doc, cid, "dy", 0.0) != 0.0)
                            || svg_prop_str(doc, cid, "y").is_some())
                    {
                        self.break_line();
                    }
                    self.walk(doc, cid, cfs, cbold, depth + 1);
                    if is_html_blk && self.has_text && self.cur_w > 0.0 {
                        self.pending_break = true;
                    }
                }
                _ => {}
            }
        }
    }

    fn finish(mut self) -> (f64, usize) {
        if !self.has_text {
            return (0.0, 0);
        }
        if self.cur_w > self.max_w {
            self.max_w = self.cur_w;
        }
        (self.max_w, self.breaks.saturating_add(1))
    }
}

fn measure_text_elem_mode(doc: &Document, id: NodeId, html_breaks: bool) -> (f64, f64, usize) {
    let (fs, bold) = inherited_text_style(doc, id);
    let mut acc = TextAccum::new(html_breaks);
    acc.walk(doc, id, fs, bold, 0);
    let (w, lines) = acc.finish();
    (w, fs, lines)
}

fn measure_text_elem(doc: &Document, id: NodeId) -> (f64, f64, usize) {
    measure_text_elem_mode(doc, id, false)
}

fn parse_css_px_f64(raw: &str, font_size: f64) -> Option<f64> {
    let t = raw.trim().to_ascii_lowercase();
    let v = if let Some(n) = t.strip_suffix("px") {
        n.trim().parse::<f64>().ok()?
    } else if let Some(n) = t.strip_suffix("pt") {
        n.trim().parse::<f64>().ok()? * (4.0 / 3.0)
    } else if let Some(n) = t.strip_suffix("rem") {
        n.trim().parse::<f64>().ok()? * DEFAULT_SVG_FONT_SIZE
    } else if let Some(n) = t.strip_suffix("em") {
        n.trim().parse::<f64>().ok()? * font_size
    } else {
        t.parse::<f64>().ok()?
    };
    (v.is_finite() && v >= 0.0).then_some(v)
}

fn inline_padding_hv(doc: &Document, id: NodeId, fs: f64) -> (f64, f64) {
    let (mut top, mut right, mut bottom, mut left) = (0.0, 0.0, 0.0, 0.0);
    if let Some(sh) = inline_style_prop(doc, id, "padding") {
        let vals: Vec<f64> = sh
            .split_whitespace()
            .filter_map(|tok| parse_css_px_f64(tok, fs))
            .collect();
        match vals.as_slice() {
            [a] => {
                top = *a;
                right = *a;
                bottom = *a;
                left = *a;
            }
            [v, h] => {
                top = *v;
                bottom = *v;
                right = *h;
                left = *h;
            }
            [t, h, b] => {
                top = *t;
                right = *h;
                left = *h;
                bottom = *b;
            }
            [t, r, b, l, ..] => {
                top = *t;
                right = *r;
                bottom = *b;
                left = *l;
            }
            _ => {}
        }
    }
    if let Some(v) = inline_style_prop(doc, id, "padding-top").and_then(|s| parse_css_px_f64(s, fs))
    {
        top = v;
    }
    if let Some(v) =
        inline_style_prop(doc, id, "padding-right").and_then(|s| parse_css_px_f64(s, fs))
    {
        right = v;
    }
    if let Some(v) =
        inline_style_prop(doc, id, "padding-bottom").and_then(|s| parse_css_px_f64(s, fs))
    {
        bottom = v;
    }
    if let Some(v) =
        inline_style_prop(doc, id, "padding-left").and_then(|s| parse_css_px_f64(s, fs))
    {
        left = v;
    }
    (left + right, top + bottom)
}

fn resolve_fo_line_height(doc: &Document, id: NodeId, fs: f64) -> f64 {
    let mut cur = Some(id);
    for _ in 0..MAX_SVG_DEPTH {
        let Some(nid) = cur else { break };
        if let Some(raw) = inline_style_prop(doc, nid, "line-height") {
            let t = raw.trim().to_ascii_lowercase();
            if let Ok(mult) = t.parse::<f64>() {
                if mult.is_finite() && mult > 0.0 {
                    return mult * fs;
                }
            }
            if let Some(px) = parse_css_px_f64(&t, fs) {
                if px > 0.0 {
                    return px;
                }
            }
        }
        if doc
            .element(nid)
            .is_some_and(|e| e.tag.eq_ignore_ascii_case("foreignobject"))
        {
            break;
        }
        cur = doc.node(nid).and_then(|n| n.parent);
    }
    FO_LINE_HEIGHT_FACTOR * fs
}

fn measure_foreign_object_child_rect(doc: &Document, id: NodeId) -> (f64, f64, f64, f64) {
    let Some(el) = doc.element(id) else {
        return (0.0, 0.0, 0.0, 0.0);
    };
    let low = el.tag.to_ascii_lowercase();
    if is_non_rendered_svg_tag(&low) || is_svg_display_none(doc, id) {
        return (0.0, 0.0, 0.0, 0.0);
    }
    let (mut tw, fs, mut lines) = measure_text_elem_mode(doc, id, true);
    let (pad_h, pad_v) = inline_padding_hv(doc, id, fs);
    let is_border_box = inline_style_prop(doc, id, "box-sizing")
        .is_some_and(|v| v.eq_ignore_ascii_case("border-box"));
    let is_nowrap = inline_style_prop(doc, id, "white-space")
        .is_some_and(|v| v.eq_ignore_ascii_case("nowrap"));
    if !is_nowrap && tw > 0.0 {
        if let Some(mw) = inline_style_prop(doc, id, "max-width")
            .and_then(|s| parse_css_px_f64(s, fs))
            .filter(|&m| m > 0.0 && tw > m)
        {
            let wrapped = (tw / mw).ceil() as usize;
            lines = lines.max(wrapped);
            tw = mw;
        }
    }
    let expl_w = inline_style_prop(doc, id, "width").and_then(|s| parse_css_px_f64(s, fs));
    let expl_h = inline_style_prop(doc, id, "height").and_then(|s| parse_css_px_f64(s, fs));
    let w = match expl_w {
        Some(ew) if is_border_box => ew,
        Some(ew) => ew + pad_h,
        None => tw + pad_h,
    };
    let lh = resolve_fo_line_height(doc, id, fs);
    let h = match expl_h {
        Some(eh) if is_border_box => eh,
        Some(eh) => eh + pad_v,
        None if lines > 0 => lh * (lines as f64) + pad_v,
        None => pad_v,
    };
    let fw = if w.is_finite() && w > 0.0 { w } else { 0.0 };
    let fh = if h.is_finite() && h > 0.0 { h } else { 0.0 };
    (0.0, 0.0, fw, fh)
}

/// Returns intrinsic `(x, y, width, height)` for an element inside an `<svg>`
/// subtree (including HTML descendants of `<foreignObject>`), or `None` if the
/// element is outside every `<svg>` subtree so normal HTML layout is untouched.
pub(crate) fn measure_svg_subtree_rect(doc: &Document, id: NodeId) -> Option<(f64, f64, f64, f64)> {
    let el = doc.element(id)?;
    let is_svg_root = el.tag.eq_ignore_ascii_case("svg");
    if !is_svg_root && !has_svg_ancestor(doc, id) {
        return None;
    }
    if has_foreign_object_ancestor(doc, id) {
        return Some(measure_foreign_object_child_rect(doc, id));
    }
    if !is_svg_graphics_tag(doc, id, &el.tag) {
        return Some((0.0, 0.0, 0.0, 0.0));
    }
    Some(compute_elem_bounds(doc, id, AFFINE_IDENTITY, 0).to_xywh())
}

fn parse_points_f64(doc: &Document, id: NodeId) -> Vec<(f64, f64)> {
    let nums = parse_f32_list(doc.get_attr(id, "points").unwrap_or(""));
    nums.chunks_exact(2)
        .filter_map(|c| Some((f64::from(*c.first()?), f64::from(*c.get(1)?))))
        .collect()
}

fn child_transform(doc: &Document, id: NodeId) -> [f32; 6] {
    doc.get_attr(id, "transform").map_or(AFFINE_IDENTITY, parse_svg_transform)
}

fn compute_elem_bounds(doc: &Document, id: NodeId, mat: [f32; 6], depth: usize) -> Bounds {
    let mut b = Bounds::empty();
    if depth > MAX_SVG_DEPTH {
        return b;
    }
    let Some(el) = doc.element(id) else { return b };
    let low = el.tag.to_ascii_lowercase();
    if depth > 0 && (is_non_rendered_svg_tag(&low) || is_svg_display_none(doc, id)) {
        return b;
    }
    match low.as_str() {
        "rect" | "image" => {
            let x = attr_f64(doc, id, "x", 0.0);
            let y = attr_f64(doc, id, "y", 0.0);
            let w = attr_f64(doc, id, "width", 0.0).max(0.0);
            let h = attr_f64(doc, id, "height", 0.0).max(0.0);
            b.push_rect(mat, x, y, w, h);
        }
        "circle" => {
            let cx = attr_f64(doc, id, "cx", 0.0);
            let cy = attr_f64(doc, id, "cy", 0.0);
            let r = attr_f64(doc, id, "r", 0.0).max(0.0);
            b.push_rect(mat, cx - r, cy - r, r * 2.0, r * 2.0);
        }
        "ellipse" => {
            let cx = attr_f64(doc, id, "cx", 0.0);
            let cy = attr_f64(doc, id, "cy", 0.0);
            let rx = attr_f64(doc, id, "rx", 0.0).max(0.0);
            let ry = attr_f64(doc, id, "ry", 0.0).max(0.0);
            b.push_rect(mat, cx - rx, cy - ry, rx * 2.0, ry * 2.0);
        }
        "line" => {
            let x1 = attr_f64(doc, id, "x1", 0.0);
            let y1 = attr_f64(doc, id, "y1", 0.0);
            let x2 = attr_f64(doc, id, "x2", 0.0);
            let y2 = attr_f64(doc, id, "y2", 0.0);
            b.push_tx_pt(mat, x1, y1);
            b.push_tx_pt(mat, x2, y2);
        }
        "polygon" | "polyline" => {
            for (px, py) in parse_points_f64(doc, id) {
                b.push_tx_pt(mat, px, py);
            }
        }
        "path" => {
            let subs = parse_svg_paths(doc.get_attr(id, "d").unwrap_or(""), identity_svg_ctx(mat));
            for (pts, _) in subs {
                for (px, py) in pts {
                    b.push_pt(f64::from(px), f64::from(py));
                }
            }
        }
        "text" | "tspan" | "textpath" => {
            let (w, fs, lines) = measure_text_elem(doc, id);
            if lines > 0 {
                let x = attr_f64(doc, id, "x", 0.0);
                let y = attr_f64(doc, id, "y", 0.0);
                let anchor = svg_prop_str(doc, id, "text-anchor").unwrap_or("start").trim();
                let x0 = if anchor.eq_ignore_ascii_case("middle") {
                    x - w * 0.5
                } else if anchor.eq_ignore_ascii_case("end") {
                    x - w
                } else {
                    x
                };
                let h = SVG_LINE_HEIGHT_FACTOR * fs * (lines as f64);
                let y0 = y - SVG_ASCENT_FACTOR * fs;
                b.push_rect(mat, x0, y0, w, h);
            }
        }
        "foreignobject" => {
            let x = attr_f64(doc, id, "x", 0.0);
            let y = attr_f64(doc, id, "y", 0.0);
            let has_w = svg_prop_str(doc, id, "width").is_some();
            let has_h = svg_prop_str(doc, id, "height").is_some();
            let (tw, fs, lines) = if has_w && has_h {
                (0.0, DEFAULT_SVG_FONT_SIZE, 0)
            } else {
                measure_text_elem(doc, id)
            };
            let w = if has_w { attr_f64(doc, id, "width", 0.0).max(0.0) } else { tw };
            let h = if has_h {
                attr_f64(doc, id, "height", 0.0).max(0.0)
            } else {
                SVG_LINE_HEIGHT_FACTOR * fs * (lines.max(1) as f64)
            };
            b.push_rect(mat, x, y, w, h);
        }
        "use" => {
            let href = doc.get_attr(id, "href").or_else(|| doc.get_attr(id, "xlink:href"));
            if let Some(frag) = href.and_then(|s| s.trim().strip_prefix('#')) {
                if let Some(target) = doc.get_element_by_id(frag) {
                    let dx = attr_f32(doc, id, "x", 0.0);
                    let dy = attr_f32(doc, id, "y", 0.0);
                    let shifted = mul_affine(mat, [1.0, 0.0, 0.0, 1.0, dx, dy]);
                    let cm = mul_affine(shifted, child_transform(doc, target));
                    b.union_with(compute_elem_bounds(doc, target, cm, depth + 1));
                }
            }
        }
        _ => {
            if let Some(node) = doc.node(id) {
                for &cid in &node.children {
                    if doc.element(cid).is_some() {
                        let cm = mul_affine(mat, child_transform(doc, cid));
                        b.union_with(compute_elem_bounds(doc, cid, cm, depth + 1));
                    }
                }
            }
        }
    }
    b
}

fn clamp_dist(raw: f64, total: f64) -> f64 {
    if raw.is_finite() {
        raw.max(0.0).min(total)
    } else if raw.is_infinite() && raw.is_sign_positive() {
        total
    } else {
        0.0
    }
}

fn subpath_point_at(subpaths: &[(Vec<(f64, f64)>, bool)], target: Option<f64>) -> (f64, (f64, f64)) {
    let mut total = 0.0;
    let mut first_pt = None::<(f64, f64)>;
    let mut last_pt = (0.0, 0.0);
    for (pts, closed) in subpaths {
        if pts.is_empty() {
            continue;
        }
        if first_pt.is_none() {
            first_pt = Some(pts[0]);
        }
        last_pt = pts[0];
        let seg_count = pts.len().saturating_sub(1);
        for i in 0..seg_count {
            let (p0, p1) = (pts[i], pts[i + 1]);
            let seg = (p1.0 - p0.0).hypot(p1.1 - p0.1);
            if let Some(d) = target {
                if total + seg >= d && seg > 0.0 {
                    let t = (d - total) / seg;
                    return (d, (p0.0 + (p1.0 - p0.0) * t, p0.1 + (p1.1 - p0.1) * t));
                }
            }
            total += seg;
            last_pt = p1;
        }
        if *closed && pts.len() >= 2 {
            let (p0, p1) = (pts[pts.len() - 1], pts[0]);
            let seg = (p1.0 - p0.0).hypot(p1.1 - p0.1);
            if seg > 1e-9 {
                if let Some(d) = target {
                    if total + seg >= d {
                        let t = (d - total) / seg;
                        return (d, (p0.0 + (p1.0 - p0.0) * t, p0.1 + (p1.1 - p0.1) * t));
                    }
                }
                total += seg;
                last_pt = p1;
            }
        }
    }
    match target {
        Some(d) if d <= 0.0 => (total, first_pt.unwrap_or((0.0, 0.0))),
        _ => (total, last_pt),
    }
}

fn ellipse_perimeter(rx: f64, ry: f64) -> f64 {
    if rx <= 0.0 && ry <= 0.0 {
        return 0.0;
    }
    let sum = rx + ry;
    let h = ((rx - ry) / sum).powi(2);
    PI * sum * (1.0 + (3.0 * h) / (10.0 + (4.0 - 3.0 * h).sqrt()))
}

fn rect_len_and_point(doc: &Document, id: NodeId, dist_opt: Option<f64>) -> (f64, (f64, f64)) {
    let x = attr_f64(doc, id, "x", 0.0);
    let y = attr_f64(doc, id, "y", 0.0);
    let w = attr_f64(doc, id, "width", 0.0).max(0.0);
    let h = attr_f64(doc, id, "height", 0.0).max(0.0);
    let total = 2.0 * (w + h);
    let Some(raw) = dist_opt else { return (total, (x, y)) };
    let d = clamp_dist(raw, total);
    let pt = if d <= w {
        (x + d, y)
    } else if d <= w + h {
        (x + w, y + (d - w))
    } else if d <= 2.0 * w + h {
        (x + w - (d - w - h), y + h)
    } else {
        (x, y + h - (d - 2.0 * w - h))
    };
    (total, pt)
}

fn shape_len_and_point(doc: &Document, id: NodeId, tag: &str, dist_opt: Option<f64>) -> (f64, (f64, f64)) {
    match tag.to_ascii_lowercase().as_str() {
        "line" => {
            let (x1, y1) = (attr_f64(doc, id, "x1", 0.0), attr_f64(doc, id, "y1", 0.0));
            let (x2, y2) = (attr_f64(doc, id, "x2", 0.0), attr_f64(doc, id, "y2", 0.0));
            let total = (x2 - x1).hypot(y2 - y1);
            let t = match (dist_opt, total > 0.0) {
                (Some(raw), true) => clamp_dist(raw, total) / total,
                _ => 0.0,
            };
            (total, (x1 + (x2 - x1) * t, y1 + (y2 - y1) * t))
        }
        "rect" => rect_len_and_point(doc, id, dist_opt),
        "circle" => {
            let (cx, cy) = (attr_f64(doc, id, "cx", 0.0), attr_f64(doc, id, "cy", 0.0));
            let r = attr_f64(doc, id, "r", 0.0).max(0.0);
            let total = 2.0 * PI * r;
            let theta = match (dist_opt, r > 0.0) {
                (Some(raw), true) => clamp_dist(raw, total) / r,
                _ => 0.0,
            };
            (total, (cx + r * theta.cos(), cy + r * theta.sin()))
        }
        "ellipse" => {
            let (cx, cy) = (attr_f64(doc, id, "cx", 0.0), attr_f64(doc, id, "cy", 0.0));
            let (rx, ry) = (attr_f64(doc, id, "rx", 0.0).max(0.0), attr_f64(doc, id, "ry", 0.0).max(0.0));
            let total = ellipse_perimeter(rx, ry);
            let Some(raw) = dist_opt else { return (total, (cx + rx, cy)) };
            if total <= 0.0 {
                return (0.0, (cx, cy));
            }
            let pts: Vec<(f64, f64)> = (0..=ELLIPSE_ARC_SEGS)
                .map(|i| {
                    let a = 2.0 * PI * (i as f64) / (ELLIPSE_ARC_SEGS as f64);
                    (cx + rx * a.cos(), cy + ry * a.sin())
                })
                .collect();
            let sub = [(pts, false)];
            let (poly_len, _) = subpath_point_at(&sub, None);
            let scaled = clamp_dist(raw, total) * (poly_len / total);
            let (_, pt) = subpath_point_at(&sub, Some(scaled));
            (total, pt)
        }
        "polyline" | "polygon" => {
            let closed = tag.eq_ignore_ascii_case("polygon");
            let sub = [(parse_points_f64(doc, id), closed)];
            let (total, _) = subpath_point_at(&sub, None);
            match dist_opt {
                Some(raw) => (total, subpath_point_at(&sub, Some(clamp_dist(raw, total))).1),
                None => (total, (0.0, 0.0)),
            }
        }
        "path" => {
            let raw_subs = parse_svg_paths(
                doc.get_attr(id, "d").unwrap_or(""),
                identity_svg_ctx(AFFINE_IDENTITY),
            );
            let subs: Vec<(Vec<(f64, f64)>, bool)> = raw_subs
                .into_iter()
                .map(|(pts, closed)| {
                    (pts.into_iter().map(|(x, y)| (f64::from(x), f64::from(y))).collect(), closed)
                })
                .collect();
            let (total, _) = subpath_point_at(&subs, None);
            match dist_opt {
                Some(raw) => (total, subpath_point_at(&subs, Some(clamp_dist(raw, total))).1),
                None => (total, (0.0, 0.0)),
            }
        }
        _ => (0.0, (0.0, 0.0)),
    }
}

/// Dispatches W3C SVG 2 `getBBox`, `getComputedTextLength`, `getTotalLength`,
/// and `getPointAtLength` on valid SVG element receivers only.
pub(crate) fn try_call_svg_geom_method(
    vm: &mut RegVm,
    id: usize,
    name: &str,
    args: &[JsWord],
    doc: Option<&mut Document>,
) -> Result<Option<JsWord>, JsTrap> {
    let tag_opt = {
        let d = doc.as_deref().unwrap_or(&vm.detached_dom);
        d.element(id).map(|e| e.tag.clone())
    };
    let Some(tag) = tag_opt else { return Ok(None) };
    match name {
        "getBBox" => {
            let (x, y, w, h) = {
                let d = doc.as_deref().unwrap_or(&vm.detached_dom);
                if !is_svg_graphics_tag(d, id, &tag) {
                    return Ok(None);
                }
                compute_elem_bounds(d, id, AFFINE_IDENTITY, 0).to_xywh()
            };
            Ok(Some(make_dom_rect_obj(vm, x, y, w, h)?))
        }
        "getComputedTextLength" => {
            if !is_svg_text_content_tag(&tag) {
                return Ok(None);
            }
            let width = {
                let d = doc.as_deref().unwrap_or(&vm.detached_dom);
                measure_text_elem(d, id).0
            };
            Ok(Some(JsWord::from_f64(width)))
        }
        "getTotalLength" => {
            if !is_svg_geometry_tag(&tag) {
                return Ok(None);
            }
            let total = {
                let d = doc.as_deref().unwrap_or(&vm.detached_dom);
                shape_len_and_point(d, id, &tag, None).0
            };
            Ok(Some(JsWord::from_f64(total)))
        }
        "getPointAtLength" => {
            if !is_svg_geometry_tag(&tag) {
                return Ok(None);
            }
            let dist = args.first().map_or(0.0, |&w| vm.to_num(w));
            let (px, py) = {
                let d = doc.as_deref().unwrap_or(&vm.detached_dom);
                shape_len_and_point(d, id, &tag, Some(dist)).1
            };
            let pt = vm.alloc_obj(None)?;
            vm.set_own_slot_name(pt, "x", JsWord::from_f64(px))?;
            vm.set_own_slot_name(pt, "y", JsWord::from_f64(py))?;
            Ok(Some(pt))
        }
        _ => Ok(None),
    }
}
