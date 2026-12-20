//! SVG paint sources (solid, linearGradient, radialGradient), clipPath registry, and sampling.

use std::collections::BTreeMap;

use crate::css_cascade::StyleV2;
use crate::css_layout::ColorRgba;
use crate::css_props::parse_color;
use crate::html_dom::{Document, NodeId};
use crate::svg_parse::{
    apply_affine, css_paint_override, inv_affine, parse_svg_transform, parse_url_ref,
    resolve_opacity_f32, resolve_opacity_styled, scale_color_alpha, svg_prop_str, AFFINE_IDENTITY,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum GradUnits {
    ObjectBBox,
    UserSpace,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SpreadMethod {
    Pad,
    Reflect,
    Repeat,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct GradientStop {
    pub(crate) offset: f32,
    pub(crate) color: ColorRgba,
}

#[derive(Clone, Debug)]
pub(crate) struct LinearGradDef {
    pub(crate) x1: f32,
    pub(crate) y1: f32,
    pub(crate) x2: f32,
    pub(crate) y2: f32,
    pub(crate) units: GradUnits,
    pub(crate) spread: SpreadMethod,
    pub(crate) inv_xform: [f32; 6],
    pub(crate) stops: Vec<GradientStop>,
}

#[derive(Clone, Debug)]
pub(crate) struct RadialGradDef {
    pub(crate) cx: f32,
    pub(crate) cy: f32,
    pub(crate) r: f32,
    pub(crate) fx: f32,
    pub(crate) fy: f32,
    pub(crate) units: GradUnits,
    pub(crate) spread: SpreadMethod,
    pub(crate) inv_xform: [f32; 6],
    pub(crate) stops: Vec<GradientStop>,
}

#[derive(Clone, Debug)]
pub(crate) enum PaintSource {
    Solid(ColorRgba),
    Linear(LinearGradDef),
    Radial(RadialGradDef),
}

impl PaintSource {
    pub(crate) fn with_alpha_scale(&self, alpha_scale: f32) -> Self {
        if alpha_scale >= 0.999 {
            return self.clone();
        }
        match self {
            Self::Solid(c) => Self::Solid(scale_color_alpha(*c, alpha_scale)),
            Self::Linear(g) => {
                let mut out = g.clone();
                for s in &mut out.stops {
                    s.color = scale_color_alpha(s.color, alpha_scale);
                }
                Self::Linear(out)
            }
            Self::Radial(g) => {
                let mut out = g.clone();
                for s in &mut out.stops {
                    s.color = scale_color_alpha(s.color, alpha_scale);
                }
                Self::Radial(out)
            }
        }
    }

    pub(crate) fn is_visible(&self) -> bool {
        match self {
            Self::Solid(c) => c.a > 0,
            Self::Linear(g) => !g.stops.is_empty(),
            Self::Radial(g) => !g.stops.is_empty(),
        }
    }
}

#[derive(Default)]
pub(crate) struct SvgDefs {
    pub(crate) gradients: BTreeMap<String, PaintSource>,
    pub(crate) clip_paths: BTreeMap<String, NodeId>,
}

impl SvgDefs {
    pub(crate) fn collect(doc: &Document, svg_root: NodeId) -> Self {
        let mut defs = Self::default();
        collect_defs_rec(doc, svg_root, &mut defs, 0);
        defs
    }
}

fn collect_defs_rec(doc: &Document, id: NodeId, defs: &mut SvgDefs, depth: usize) {
    if depth > 32 {
        return;
    }
    if let Some(el) = doc.element(id) {
        if let Some(eid) = doc.get_attr(id, "id").map(str::trim).filter(|s| !s.is_empty()) {
            let tag = el.tag.as_str();
            if tag.eq_ignore_ascii_case("lineargradient") {
                if let Some(g) = parse_linear_gradient(doc, id, 0) {
                    defs.gradients.insert(eid.to_string(), PaintSource::Linear(g));
                }
            } else if tag.eq_ignore_ascii_case("radialgradient") {
                if let Some(g) = parse_radial_gradient(doc, id, 0) {
                    defs.gradients.insert(eid.to_string(), PaintSource::Radial(g));
                }
            } else if tag.eq_ignore_ascii_case("clippath") {
                defs.clip_paths.insert(eid.to_string(), id);
            }
        }
    }
    if let Some(node) = doc.node(id) {
        for &cid in &node.children {
            collect_defs_rec(doc, cid, defs, depth.saturating_add(1));
        }
    }
}

fn parse_grad_coord(raw: Option<&str>, def: f32) -> f32 {
    let Some(t) = raw.map(str::trim).filter(|s| !s.is_empty()) else {
        return def;
    };
    if let Some(pct) = t.strip_suffix('%') {
        pct.trim()
            .parse::<f32>()
            .ok()
            .filter(|v| v.is_finite())
            .map_or(def, |v| v * 0.01)
    } else {
        t.trim_end_matches("px")
            .trim()
            .parse::<f32>()
            .ok()
            .filter(|v| v.is_finite())
            .unwrap_or(def)
    }
}

fn parse_grad_units(doc: &Document, id: NodeId) -> GradUnits {
    match doc
        .get_attr(id, "gradientunits")
        .or_else(|| doc.get_attr(id, "gradientUnits"))
    {
        Some(v) if v.trim().eq_ignore_ascii_case("userspaceonuse") => GradUnits::UserSpace,
        _ => GradUnits::ObjectBBox,
    }
}

fn parse_spread_method(doc: &Document, id: NodeId) -> SpreadMethod {
    match doc
        .get_attr(id, "spreadmethod")
        .or_else(|| doc.get_attr(id, "spreadMethod"))
    {
        Some(v) if v.trim().eq_ignore_ascii_case("reflect") => SpreadMethod::Reflect,
        Some(v) if v.trim().eq_ignore_ascii_case("repeat") => SpreadMethod::Repeat,
        _ => SpreadMethod::Pad,
    }
}

fn parse_grad_stops(doc: &Document, id: NodeId, depth: usize) -> Vec<GradientStop> {
    let mut stops = Vec::new();
    let mut prev_off = 0.0f32;
    if let Some(node) = doc.node(id) {
        for &cid in &node.children {
            if !doc.element(cid).is_some_and(|e| e.tag.eq_ignore_ascii_case("stop")) {
                continue;
            }
            let raw_off = parse_grad_coord(doc.get_attr(cid, "offset"), 0.0);
            let offset = prev_off.max(raw_off.min(1.0).max(0.0));
            prev_off = offset;
            let base_c = svg_prop_str(doc, cid, "stop-color")
                .and_then(parse_color)
                .unwrap_or(ColorRgba::BLACK);
            let op = resolve_opacity_f32(doc, cid, "stop-opacity", 1.0);
            stops.push(GradientStop { offset, color: scale_color_alpha(base_c, op) });
        }
    }
    if stops.is_empty() && depth < 4 {
        let href = doc.get_attr(id, "href").or_else(|| doc.get_attr(id, "xlink:href"));
        if let Some(tid) = href
            .and_then(|s| s.trim().strip_prefix('#'))
            .and_then(|t| doc.get_element_by_id(t))
        {
            return parse_grad_stops(doc, tid, depth.saturating_add(1));
        }
    }
    stops
}

fn parse_grad_xform(doc: &Document, id: NodeId) -> [f32; 6] {
    doc.get_attr(id, "gradienttransform")
        .or_else(|| doc.get_attr(id, "gradientTransform"))
        .map_or(AFFINE_IDENTITY, |raw| inv_affine(parse_svg_transform(raw)))
}

fn parse_linear_gradient(doc: &Document, id: NodeId, depth: usize) -> Option<LinearGradDef> {
    let stops = parse_grad_stops(doc, id, depth);
    if stops.is_empty() {
        return None;
    }
    Some(LinearGradDef {
        x1: parse_grad_coord(doc.get_attr(id, "x1"), 0.0),
        y1: parse_grad_coord(doc.get_attr(id, "y1"), 0.0),
        x2: parse_grad_coord(doc.get_attr(id, "x2"), 1.0),
        y2: parse_grad_coord(doc.get_attr(id, "y2"), 0.0),
        units: parse_grad_units(doc, id),
        spread: parse_spread_method(doc, id),
        inv_xform: parse_grad_xform(doc, id),
        stops,
    })
}

fn parse_radial_gradient(doc: &Document, id: NodeId, depth: usize) -> Option<RadialGradDef> {
    let stops = parse_grad_stops(doc, id, depth);
    if stops.is_empty() {
        return None;
    }
    let cx = parse_grad_coord(doc.get_attr(id, "cx"), 0.5);
    let cy = parse_grad_coord(doc.get_attr(id, "cy"), 0.5);
    let r = parse_grad_coord(doc.get_attr(id, "r"), 0.5);
    let fx = doc.get_attr(id, "fx").map_or(cx, |v| parse_grad_coord(Some(v), cx));
    let fy = doc.get_attr(id, "fy").map_or(cy, |v| parse_grad_coord(Some(v), cy));
    Some(RadialGradDef {
        cx,
        cy,
        r,
        fx,
        fy,
        units: parse_grad_units(doc, id),
        spread: parse_spread_method(doc, id),
        inv_xform: parse_grad_xform(doc, id),
        stops,
    })
}

pub(crate) fn resolve_paint_source_styled(
    doc: &Document,
    id: NodeId,
    attr: &str,
    fb: Option<&PaintSource>,
    cur: ColorRgba,
    defs: &SvgDefs,
    st: Option<&StyleV2>,
    is_root: bool,
) -> Option<PaintSource> {
    let is_fill = attr == "fill";
    let eff_cur = st.map_or(cur, |s| s.color);
    let raw = if let Some(ov) = css_paint_override(doc, id, attr, eff_cur, st, is_root) {
        ov.map(PaintSource::Solid)
    } else {
        match svg_prop_str(doc, id, attr) {
            Some(v) if v.eq_ignore_ascii_case("none") => return None,
            Some(v) if v.eq_ignore_ascii_case("currentcolor") => Some(PaintSource::Solid(eff_cur)),
            Some(v) => {
                if let Some(gid) = parse_url_ref(v) {
                    defs.gradients.get(gid).cloned().or_else(|| fb.cloned())
                } else {
                    parse_color(v).map(PaintSource::Solid).or_else(|| fb.cloned())
                }
            }
            None => fb.cloned(),
        }
    };
    let op = resolve_opacity_styled(doc, id, is_fill, st, is_root, 1.0);
    raw.map(|p| p.with_alpha_scale(op))
}

#[inline]
fn apply_spread(t: f32, spread: SpreadMethod) -> f32 {
    if !t.is_finite() {
        return 0.0;
    }
    match spread {
        SpreadMethod::Pad => t.min(1.0).max(0.0),
        SpreadMethod::Repeat => t - t.floor(),
        SpreadMethod::Reflect => {
            let m = t - 2.0 * (t * 0.5).floor();
            if m > 1.0 { 2.0 - m } else { m }
        }
    }
}

fn eval_stops_premul(stops: &[GradientStop], t: f32) -> [f32; 4] {
    let Some(first) = stops.first() else {
        return [0.0; 4];
    };
    if t <= first.offset || stops.len() == 1 {
        return color_to_premul_f32(first.color);
    }
    for win in stops.windows(2) {
        let (a, b) = (win[0], win[1]);
        if t <= b.offset {
            let span = b.offset - a.offset;
            let f = if span > 1e-6 { ((t - a.offset) / span).min(1.0).max(0.0) } else { 1.0 };
            let ca = color_to_premul_f32(a.color);
            let cb = color_to_premul_f32(b.color);
            return [
                ca[0] + (cb[0] - ca[0]) * f,
                ca[1] + (cb[1] - ca[1]) * f,
                ca[2] + (cb[2] - ca[2]) * f,
                ca[3] + (cb[3] - ca[3]) * f,
            ];
        }
    }
    stops.last().map_or([0.0; 4], |s| color_to_premul_f32(s.color))
}

#[inline]
pub(crate) fn color_to_premul_f32(c: ColorRgba) -> [f32; 4] {
    let a = f32::from(c.a) * (1.0 / 255.0);
    [
        f32::from(c.r) * (1.0 / 255.0) * a,
        f32::from(c.g) * (1.0 / 255.0) * a,
        f32::from(c.b) * (1.0 / 255.0) * a,
        a,
    ]
}

fn grad_local_point(
    px: f32,
    py: f32,
    units: GradUnits,
    inv_world: [f32; 6],
    inv_grad_xform: [f32; 6],
    local_bbox: (f32, f32, f32, f32),
) -> (f32, f32) {
    let (lx, ly) = apply_affine(inv_world, px, py);
    let base = match units {
        GradUnits::UserSpace => (lx, ly),
        GradUnits::ObjectBBox => {
            let bw = if local_bbox.2.abs() > 1e-6 { local_bbox.2 } else { 1.0 };
            let bh = if local_bbox.3.abs() > 1e-6 { local_bbox.3 } else { 1.0 };
            ((lx - local_bbox.0) / bw, (ly - local_bbox.1) / bh)
        }
    };
    apply_affine(inv_grad_xform, base.0, base.1)
}

#[inline]
pub(crate) fn sample_paint_premul(
    src: &PaintSource,
    px: f32,
    py: f32,
    inv_world: [f32; 6],
    local_bbox: (f32, f32, f32, f32),
) -> [f32; 4] {
    match src {
        PaintSource::Solid(c) => color_to_premul_f32(*c),
        PaintSource::Linear(g) => {
            let (gx, gy) =
                grad_local_point(px, py, g.units, inv_world, g.inv_xform, local_bbox);
            let dx = g.x2 - g.x1;
            let dy = g.y2 - g.y1;
            let len2 = dx * dx + dy * dy;
            let t = if len2 > 1e-12 { ((gx - g.x1) * dx + (gy - g.y1) * dy) / len2 } else { 0.0 };
            eval_stops_premul(&g.stops, apply_spread(t, g.spread))
        }
        PaintSource::Radial(g) => {
            let (gx, gy) =
                grad_local_point(px, py, g.units, inv_world, g.inv_xform, local_bbox);
            let r = g.r.abs().max(1e-6);
            let dfx = gx - g.fx;
            let dfy = gy - g.fy;
            let t = if (g.fx - g.cx).abs() < 1e-5 && (g.fy - g.cy).abs() < 1e-5 {
                (dfx * dfx + dfy * dfy).sqrt() / r
            } else {
                let fx = g.fx - g.cx;
                let fy = g.fy - g.cy;
                let a = dfx * dfx + dfy * dfy;
                if a <= 1e-12 {
                    0.0
                } else {
                    let b = 2.0 * (fx * dfx + fy * dfy);
                    let c = fx * fx + fy * fy - r * r;
                    let disc = (b * b - 4.0 * a * c).max(0.0).sqrt();
                    let u = (-b + disc) / (2.0 * a);
                    if u > 1e-6 { 1.0 / u } else { 1.0 }
                }
            };
            eval_stops_premul(&g.stops, apply_spread(t, g.spread))
        }
    }
}

