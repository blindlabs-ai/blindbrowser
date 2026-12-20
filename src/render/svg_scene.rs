//! Compositional SVG Scene Monoid: layered Porter-Duff RGBA, clipPath masks, and geometry.

use crate::css_cascade::StyleV2;
use crate::css_layout::{ColorRgba, RectU32};
use crate::html_dom::{Document, NodeId};
use crate::render::svg_paint::{resolve_paint_source_styled, PaintSource, SvgDefs};
use crate::render::svg_scanline::{
    accumulate_mask_subpaths, build_stroke_polys, paint_axis_rect_fill, paint_axis_rect_stroke,
    paint_circle_aa, paint_subpaths, PremulLayer,
};
use crate::svg_parse::{
    attr_f32, inv_affine, is_svg_display_none, is_svg_visibility_hidden, mul_affine,
    parse_f32_list, parse_preserve_aspect_ratio, parse_svg_paths, parse_svg_transform,
    parse_url_ref, parse_viewbox, resolve_fill_rule, resolve_opacity_f32, resolve_rect_radii,
    resolve_stroke_width_opt, svg_prop_str, FillRule, PreserveAspectRatio, SvgCtx, ViewBox,
    AFFINE_IDENTITY,
};

const MAX_RGBA_PIXELS: u32 = 16_777_216;

pub(crate) fn render_svg_element_rgba(
    doc: &Document,
    svg_id: NodeId,
    width: u32,
    height: u32,
    current_color: ColorRgba,
) -> Option<(u32, u32, Vec<u8>)> {
    render_svg_element_rgba_styled(doc, svg_id, width, height, current_color, None)
}

pub(crate) fn render_svg_element_rgba_styled(
    doc: &Document,
    svg_id: NodeId,
    width: u32,
    height: u32,
    current_color: ColorRgba,
    styles: Option<&[StyleV2]>,
) -> Option<(u32, u32, Vec<u8>)> {
    if is_svg_display_none(doc, svg_id) {
        let total = width.checked_mul(height)?;
        if width == 0 || height == 0 || total > MAX_RGBA_PIXELS {
            return None;
        }
        return Some((width, height, vec![0u8; (total as usize).saturating_mul(4)]));
    }
    let mut layer = PremulLayer::new(width, height)?;
    let dst = RectU32 { x: 0, y: 0, w: width, h: height };
    let vb = doc
        .get_attr(svg_id, "viewbox")
        .or_else(|| doc.get_attr(svg_id, "viewBox"))
        .and_then(parse_viewbox)
        .unwrap_or(ViewBox {
            min_x: 0.0,
            min_y: 0.0,
            width: attr_f32(doc, svg_id, "width", width as f32).max(1.0),
            height: attr_f32(doc, svg_id, "height", height as f32).max(1.0),
        });
    let par = doc
        .get_attr(svg_id, "preserveaspectratio")
        .or_else(|| doc.get_attr(svg_id, "preserveAspectRatio"))
        .map(parse_preserve_aspect_ratio)
        .unwrap_or_default();
    let transform =
        doc.get_attr(svg_id, "transform").map_or(AFFINE_IDENTITY, parse_svg_transform);
    let defs = SvgDefs::collect(doc, svg_id);
    let root_st = styles.and_then(|s| s.get(svg_id));
    let eff_cur = root_st.map_or(current_color, |s| s.color);
    let root_fill = resolve_paint_source_styled(
        doc,
        svg_id,
        "fill",
        Some(&PaintSource::Solid(eff_cur)),
        eff_cur,
        &defs,
        root_st,
        true,
    );
    let root_stroke =
        resolve_paint_source_styled(doc, svg_id, "stroke", None, eff_cur, &defs, root_st, true);
    let sw_raw = resolve_stroke_width_opt(doc, svg_id, root_st, true).unwrap_or(1.0);
    let root_ctx = SvgCtx::with_viewbox(
        vb,
        dst,
        (0.0, 0.0, width as f32, height as f32),
        par,
        transform,
        eff_cur,
        None,
        None,
        sw_raw,
        resolve_fill_rule(doc, svg_id, FillRule::NonZero),
        1.0,
    )
    .inherit_text_style(doc, svg_id);
    let root_op = resolve_opacity_f32(doc, svg_id, "opacity", 1.0);
    let root_clip = svg_prop_str(doc, svg_id, "clip-path")
        .and_then(parse_url_ref)
        .and_then(|cid| {
            let bbox = (0.0, 0.0, vb.width, vb.height);
            build_clip_mask(doc, svg_id, &defs, cid, root_ctx, bbox, width, height)
        });
    if root_op < 0.999 || root_clip.is_some() {
        if let Some(mut sub) = PremulLayer::new(width, height) {
            let mut sub_state = SceneRenderState {
                doc, svg_root: svg_id, defs: &defs, styles, layer: &mut sub,
            };
            render_children(
                &mut sub_state, svg_id, root_ctx, &root_fill, &root_stroke, None, 0, 0,
            );
            layer.composite_over(&sub, root_op, root_clip.as_deref());
        }
    } else {
        let mut state = SceneRenderState {
            doc, svg_root: svg_id, defs: &defs, styles, layer: &mut layer,
        };
        render_children(
            &mut state, svg_id, root_ctx, &root_fill, &root_stroke, None, 0, 0,
        );
    }
    Some((width, height, layer.to_straight_rgba()))
}

struct SceneRenderState<'a> {
    doc: &'a Document,
    svg_root: NodeId,
    defs: &'a SvgDefs,
    styles: Option<&'a [StyleV2]>,
    layer: &'a mut PremulLayer,
}

fn render_children(
    st: &mut SceneRenderState<'_>,
    id: NodeId,
    ctx: SvgCtx,
    fill: &Option<PaintSource>,
    stroke: &Option<PaintSource>,
    clip: Option<&[f32]>,
    depth: usize,
    use_depth: usize,
) {
    if depth > 32 {
        return;
    }
    let Some(node) = st.doc.node(id) else { return };
    for &cid in &node.children {
        if st.doc.element(cid).is_some_and(|e| {
            matches!(e.tag.as_str(), "defs" | "symbol" | "clippath" | "clipPath")
        }) {
            continue;
        }
        render_node(st, cid, ctx, fill, stroke, clip, depth, use_depth);
    }
}

fn intersect_clips(outer: Option<&[f32]>, inner: Option<Vec<f32>>) -> Option<Vec<f32>> {
    match (outer, inner) {
        (None, None) => None,
        (None, Some(b)) => Some(b),
        (Some(a), None) => Some(a.to_vec()),
        (Some(a), Some(mut b)) => {
            for (bv, &av) in b.iter_mut().zip(a.iter()) {
                *bv *= av;
            }
            Some(b)
        }
    }
}

fn render_node(
    st: &mut SceneRenderState<'_>,
    cid: NodeId,
    parent: SvgCtx,
    parent_fill: &Option<PaintSource>,
    parent_stroke: &Option<PaintSource>,
    outer_clip: Option<&[f32]>,
    depth: usize,
    use_depth: usize,
) {
    let doc = st.doc;
    if depth > 32 || is_svg_display_none(doc, cid) {
        return;
    }
    let Some(el) = doc.element(cid) else { return };
    let transform = doc
        .get_attr(cid, "transform")
        .map_or(parent.transform, |tf| mul_affine(parent.transform, parse_svg_transform(tf)));
    let scale_x = (transform[0] * transform[0] + transform[1] * transform[1]).sqrt();
    let vb_scale = parent.stroke_vb_scale() * scale_x.max(1e-4);
    let node_st = st.styles.and_then(|s| s.get(cid));
    let eff_cur = node_st.map_or(parent.current_color, |s| s.color);
    let sw_f32 = if let Some(raw_sw) = resolve_stroke_width_opt(doc, cid, node_st, false) {
        (raw_sw.max(0.0) * vb_scale).max(0.0)
    } else {
        parent.stroke_w_f32
    };
    let node_op = resolve_opacity_f32(doc, cid, "opacity", 1.0);
    let ctx = SvgCtx {
        transform,
        current_color: eff_cur,
        stroke_w: if sw_f32 <= 0.0 { 0 } else { sw_f32.round().max(1.0) as u32 },
        stroke_w_f32: sw_f32,
        fill_rule: resolve_fill_rule(doc, cid, parent.fill_rule),
        opacity: 1.0,
        ..parent
    }
    .inherit_text_style(doc, cid);

    let fill = resolve_paint_source_styled(
        doc, cid, "fill", parent_fill.as_ref(), eff_cur, st.defs, node_st, false,
    );
    let stroke = resolve_paint_source_styled(
        doc, cid, "stroke", parent_stroke.as_ref(), eff_cur, st.defs, node_st, false,
    );
    let clip_id = svg_prop_str(doc, cid, "clip-path").and_then(parse_url_ref);

    if el.tag == "g" {
        let local_clip = clip_id.and_then(|id| {
            build_clip_mask(
                doc, st.svg_root, st.defs, id, ctx,
                (0.0, 0.0, ctx.vb.width, ctx.vb.height), st.layer.w, st.layer.h,
            )
        });
        let combined = intersect_clips(outer_clip, local_clip);
        if node_op < 0.999 || combined.is_some() {
            if let Some(mut sub) = PremulLayer::new(st.layer.w, st.layer.h) {
                let mut sub_st = SceneRenderState {
                    doc, svg_root: st.svg_root, defs: st.defs, styles: st.styles, layer: &mut sub,
                };
                render_children(
                    &mut sub_st, cid, ctx, &fill, &stroke, None, depth.saturating_add(1), use_depth,
                );
                st.layer.composite_over(&sub, node_op, combined.as_deref());
            }
        } else {
            render_children(
                st, cid, ctx, &fill, &stroke, outer_clip, depth.saturating_add(1), use_depth,
            );
        }
        return;
    }

    if el.tag == "use" {
        render_use(st, cid, ctx, &fill, &stroke, outer_clip, node_op, clip_id, depth, use_depth);
        return;
    }

    if is_svg_visibility_hidden(doc, cid) {
        return;
    }

    let eff_fill = fill.as_ref().filter(|p| p.is_visible()).map(|p| p.with_alpha_scale(node_op));
    let eff_stroke = stroke
        .as_ref()
        .filter(|p| p.is_visible() && sw_f32 > 0.0)
        .map(|p| p.with_alpha_scale(node_op));
    if eff_fill.is_none() && eff_stroke.is_none() {
        return;
    }

    let local_bbox = element_local_bbox(doc, el.tag.as_str(), cid);
    let local_clip = clip_id.and_then(|id| {
        build_clip_mask(doc, st.svg_root, st.defs, id, ctx, local_bbox, st.layer.w, st.layer.h)
    });
    let combined_clip = intersect_clips(outer_clip, local_clip);
    let clip_slice = combined_clip.as_deref();
    let inv_w = inv_affine(ctx.world_affine());

    if node_op < 0.999 && eff_fill.is_some() && eff_stroke.is_some() {
        if let Some(mut sub) = PremulLayer::new(st.layer.w, st.layer.h) {
            let full_fill = fill.as_ref().filter(|p| p.is_visible());
            let full_stroke = stroke.as_ref().filter(|p| p.is_visible() && sw_f32 > 0.0);
            paint_geometry(
                doc, el.tag.as_str(), cid, ctx, inv_w, local_bbox,
                full_fill, full_stroke, &mut sub, None,
            );
            st.layer.composite_over(&sub, node_op, clip_slice);
            return;
        }
    }

    paint_geometry(
        doc, el.tag.as_str(), cid, ctx, inv_w, local_bbox,
        eff_fill.as_ref(), eff_stroke.as_ref(), st.layer, clip_slice,
    );
}

fn render_use(
    st: &mut SceneRenderState<'_>,
    cid: NodeId,
    ctx: SvgCtx,
    fill: &Option<PaintSource>,
    stroke: &Option<PaintSource>,
    outer_clip: Option<&[f32]>,
    node_op: f32,
    clip_id: Option<&str>,
    depth: usize,
    use_depth: usize,
) {
    if use_depth >= 8 {
        return;
    }
    let doc = st.doc;
    let href = doc.get_attr(cid, "href").or_else(|| doc.get_attr(cid, "xlink:href"));
    let Some(target) = href.and_then(|s| s.trim().strip_prefix('#')).filter(|s| !s.is_empty())
    else {
        return;
    };
    let Some(tid) = doc.get_element_by_id(target) else { return };
    if tid == cid {
        return;
    }
    let ux = attr_f32(doc, cid, "x", 0.0);
    let uy = attr_f32(doc, cid, "y", 0.0);
    let mut shifted = ctx;
    if ux != 0.0 || uy != 0.0 {
        shifted.transform = mul_affine(ctx.transform, [1.0, 0.0, 0.0, 1.0, ux, uy]);
    }
    let local_clip = clip_id.and_then(|id| {
        build_clip_mask(
            doc, st.svg_root, st.defs, id, ctx,
            (0.0, 0.0, ctx.vb.width, ctx.vb.height), st.layer.w, st.layer.h,
        )
    });
    let combined = intersect_clips(outer_clip, local_clip);
    let is_sym = doc.element(tid).is_some_and(|e| matches!(e.tag.as_str(), "symbol" | "svg"));
    let mut sub_opt = if node_op < 0.999 || combined.is_some() {
        PremulLayer::new(st.layer.w, st.layer.h)
    } else {
        None
    };
    if let Some(ref mut sub) = sub_opt {
        let mut sub_st = SceneRenderState {
            doc, svg_root: st.svg_root, defs: st.defs, styles: st.styles, layer: sub,
        };
        if is_sym {
            render_children(
                &mut sub_st, tid, shifted, fill, stroke, None,
                depth.saturating_add(1), use_depth.saturating_add(1),
            );
        } else {
            render_node(
                &mut sub_st, tid, shifted, fill, stroke, None,
                depth.saturating_add(1), use_depth.saturating_add(1),
            );
        }
        st.layer.composite_over(sub, node_op, combined.as_deref());
    } else if is_sym {
        render_children(
            st, tid, shifted, fill, stroke, combined.as_deref(),
            depth.saturating_add(1), use_depth.saturating_add(1),
        );
    } else {
        render_node(
            st, tid, shifted, fill, stroke, combined.as_deref(),
            depth.saturating_add(1), use_depth.saturating_add(1),
        );
    }
}

fn element_local_bbox(doc: &Document, tag: &str, cid: NodeId) -> (f32, f32, f32, f32) {
    match tag {
        "rect" => (
            attr_f32(doc, cid, "x", 0.0),
            attr_f32(doc, cid, "y", 0.0),
            attr_f32(doc, cid, "width", 0.0),
            attr_f32(doc, cid, "height", 0.0),
        ),
        "circle" => {
            let cx = attr_f32(doc, cid, "cx", 0.0);
            let cy = attr_f32(doc, cid, "cy", 0.0);
            let r = attr_f32(doc, cid, "r", 0.0).max(0.0);
            (cx - r, cy - r, r * 2.0, r * 2.0)
        }
        "ellipse" => {
            let cx = attr_f32(doc, cid, "cx", 0.0);
            let cy = attr_f32(doc, cid, "cy", 0.0);
            let rx = attr_f32(doc, cid, "rx", 0.0).max(0.0);
            let ry = attr_f32(doc, cid, "ry", 0.0).max(0.0);
            (cx - rx, cy - ry, rx * 2.0, ry * 2.0)
        }
        "line" => {
            let x1 = attr_f32(doc, cid, "x1", 0.0);
            let y1 = attr_f32(doc, cid, "y1", 0.0);
            let x2 = attr_f32(doc, cid, "x2", 0.0);
            let y2 = attr_f32(doc, cid, "y2", 0.0);
            (x1.min(x2), y1.min(y2), (x2 - x1).abs(), (y2 - y1).abs())
        }
        "polygon" | "polyline" => {
            let nums = parse_f32_list(doc.get_attr(cid, "points").unwrap_or(""));
            let pts: Vec<(f32, f32)> =
                nums.chunks_exact(2).filter_map(|c| Some((*c.first()?, *c.get(1)?))).collect();
            pts_bbox(&pts)
        }
        "path" => {
            let id_ctx = SvgCtx::with_viewbox(
                ViewBox { min_x: 0.0, min_y: 0.0, width: 1.0, height: 1.0 },
                RectU32 { x: 0, y: 0, w: 1, h: 1 },
                (0.0, 0.0, 1.0, 1.0),
                PreserveAspectRatio::default(),
                AFFINE_IDENTITY,
                ColorRgba::BLACK,
                None,
                None,
                1.0,
                FillRule::NonZero,
                1.0,
            );
            let subs = parse_svg_paths(doc.get_attr(cid, "d").unwrap_or(""), id_ctx);
            let all_pts: Vec<(f32, f32)> = subs.into_iter().flat_map(|(p, _)| p).collect();
            pts_bbox(&all_pts)
        }
        _ => (0.0, 0.0, 1.0, 1.0),
    }
}

fn pts_bbox(pts: &[(f32, f32)]) -> (f32, f32, f32, f32) {
    let mut min_x = f32::INFINITY;
    let mut min_y = f32::INFINITY;
    let mut max_x = f32::NEG_INFINITY;
    let mut max_y = f32::NEG_INFINITY;
    for &(x, y) in pts {
        min_x = min_x.min(x);
        min_y = min_y.min(y);
        max_x = max_x.max(x);
        max_y = max_y.max(y);
    }
    if min_x.is_finite() {
        (min_x, min_y, (max_x - min_x).max(0.0), (max_y - min_y).max(0.0))
    } else {
        (0.0, 0.0, 1.0, 1.0)
    }
}

fn push_cubic_arc(
    ctx: SvgCtx,
    out: &mut Vec<(f32, f32)>,
    p0: (f32, f32),
    p1: (f32, f32),
    p2: (f32, f32),
    p3: (f32, f32),
) {
    for s in 1..=8 {
        let t = (s as f32) * 0.125;
        let mt = 1.0 - t;
        let cx = mt * mt * mt * p0.0
            + 3.0 * mt * mt * t * p1.0
            + 3.0 * mt * t * t * p2.0
            + t * t * t * p3.0;
        let cy = mt * mt * mt * p0.1
            + 3.0 * mt * mt * t * p1.1
            + 3.0 * mt * t * t * p2.1
            + t * t * t * p3.1;
        out.push(ctx.tx(cx, cy));
    }
}

fn rounded_rect_poly(
    ctx: SvgCtx,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    rx: f32,
    ry: f32,
) -> Vec<(f32, f32)> {
    const K: f32 = 0.552_284_8;
    if rx <= 1e-4 && ry <= 1e-4 {
        return vec![ctx.tx(x, y), ctx.tx(x + w, y), ctx.tx(x + w, y + h), ctx.tx(x, y + h)];
    }
    let kx = K * rx;
    let ky = K * ry;
    let mut pts = Vec::with_capacity(40);
    pts.push(ctx.tx(x + rx, y));
    pts.push(ctx.tx(x + w - rx, y));
    push_cubic_arc(
        ctx, &mut pts, (x + w - rx, y), (x + w - rx + kx, y), (x + w, y + ry - ky), (x + w, y + ry),
    );
    pts.push(ctx.tx(x + w, y + h - ry));
    push_cubic_arc(
        ctx,
        &mut pts,
        (x + w, y + h - ry),
        (x + w, y + h - ry + ky),
        (x + w - rx + kx, y + h),
        (x + w - rx, y + h),
    );
    pts.push(ctx.tx(x + rx, y + h));
    push_cubic_arc(
        ctx, &mut pts,
        (x + rx, y + h), (x + rx - kx, y + h), (x, y + h - ry + ky), (x, y + h - ry),
    );
    pts.push(ctx.tx(x, y + ry));
    push_cubic_arc(
        ctx, &mut pts, (x, y + ry), (x, y + ry - ky), (x + rx - kx, y), (x + rx, y),
    );
    pts
}

fn ellipse_poly(ctx: SvgCtx, cx: f32, cy: f32, rx: f32, ry: f32) -> Vec<(f32, f32)> {
    const N: usize = 64;
    const STEP: f32 = core::f32::consts::TAU / (N as f32);
    let (dc, ds) = (STEP.cos(), STEP.sin());
    let (mut ux, mut uy) = (1.0f32, 0.0f32);
    let mut pts = Vec::with_capacity(N);
    for _ in 0..N {
        pts.push(ctx.tx(cx + rx * ux, cy + ry * uy));
        let nx = ux * dc - uy * ds;
        let ny = ux * ds + uy * dc;
        ux = nx;
        uy = ny;
    }
    pts
}

fn build_clip_mask(
    doc: &Document,
    svg_root: NodeId,
    defs: &SvgDefs,
    clip_id: &str,
    parent_ctx: SvgCtx,
    target_bbox: (f32, f32, f32, f32),
    w: u32,
    h: u32,
) -> Option<Vec<f32>> {
    let cid = defs.clip_paths.get(clip_id).copied()?;
    let is_obb = doc
        .get_attr(cid, "clippathunits")
        .or_else(|| doc.get_attr(cid, "clipPathUnits"))
        .is_some_and(|v| v.trim().eq_ignore_ascii_case("objectboundingbox"));
    let clip_ctx = if is_obb {
        let m = [target_bbox.2, 0.0, 0.0, target_bbox.3, target_bbox.0, target_bbox.1];
        SvgCtx { transform: mul_affine(parent_ctx.transform, m), ..parent_ctx }
    } else {
        parent_ctx
    };
    let mut mask = vec![0.0f32; (w as usize).saturating_mul(h as usize)];
    collect_clip_node(doc, svg_root, cid, defs, clip_ctx, &mut mask, w, h, 0);
    if let Some(nested_id) = svg_prop_str(doc, cid, "clip-path").and_then(parse_url_ref) {
        if nested_id != clip_id {
            if let Some(nested) =
                build_clip_mask(doc, svg_root, defs, nested_id, parent_ctx, target_bbox, w, h)
            {
                for (m, &n) in mask.iter_mut().zip(nested.iter()) {
                    *m *= n;
                }
            }
        }
    }
    Some(mask)
}

fn collect_clip_node(
    doc: &Document,
    svg_root: NodeId,
    id: NodeId,
    defs: &SvgDefs,
    ctx: SvgCtx,
    mask: &mut [f32],
    w: u32,
    h: u32,
    depth: usize,
) {
    if depth > 16 {
        return;
    }
    let Some(node) = doc.node(id) else { return };
    for &cid in &node.children {
        if is_svg_display_none(doc, cid) {
            continue;
        }
        let Some(el) = doc.element(cid) else { continue };
        let transform = doc
            .get_attr(cid, "transform")
            .map_or(ctx.transform, |tf| mul_affine(ctx.transform, parse_svg_transform(tf)));
        let cctx = SvgCtx {
            transform,
            fill_rule: resolve_fill_rule(doc, cid, ctx.fill_rule),
            ..ctx
        };
        let rule = match svg_prop_str(doc, cid, "clip-rule") {
            Some(v) if v.eq_ignore_ascii_case("evenodd") => FillRule::EvenOdd,
            Some(v) if v.eq_ignore_ascii_case("nonzero") => FillRule::NonZero,
            _ => cctx.fill_rule,
        };
        match el.tag.as_str() {
            "g" => collect_clip_node(
                doc, svg_root, cid, defs, cctx, mask, w, h, depth.saturating_add(1),
            ),
            "use" => {
                let href = doc.get_attr(cid, "href").or_else(|| doc.get_attr(cid, "xlink:href"));
                if let Some(tid) = href
                    .and_then(|s| s.trim().strip_prefix('#'))
                    .and_then(|t| doc.get_element_by_id(t))
                {
                    collect_clip_node(
                        doc, svg_root, tid, defs, cctx, mask, w, h, depth.saturating_add(1),
                    );
                }
            }
            "rect" => {
                let rw = attr_f32(doc, cid, "width", 0.0);
                let rh = attr_f32(doc, cid, "height", 0.0);
                if rw > 0.0 && rh > 0.0 {
                    let (rx, ry) = resolve_rect_radii(doc, cid, rw, rh);
                    let poly = rounded_rect_poly(
                        cctx, attr_f32(doc, cid, "x", 0.0), attr_f32(doc, cid, "y", 0.0),
                        rw, rh, rx, ry,
                    );
                    accumulate_mask_subpaths(&[poly], rule, mask, w, h);
                }
            }
            "circle" => {
                let r = attr_f32(doc, cid, "r", 0.0);
                if r > 0.0 {
                    let cx = attr_f32(doc, cid, "cx", 0.0);
                    let cy = attr_f32(doc, cid, "cy", 0.0);
                    let poly = ellipse_poly(cctx, cx, cy, r, r);
                    accumulate_mask_subpaths(&[poly], rule, mask, w, h);
                }
            }
            "ellipse" => {
                let rx = attr_f32(doc, cid, "rx", 0.0);
                let ry = attr_f32(doc, cid, "ry", 0.0);
                if rx > 0.0 && ry > 0.0 {
                    let cx = attr_f32(doc, cid, "cx", 0.0);
                    let cy = attr_f32(doc, cid, "cy", 0.0);
                    let poly = ellipse_poly(cctx, cx, cy, rx, ry);
                    accumulate_mask_subpaths(&[poly], rule, mask, w, h);
                }
            }
            "polygon" => {
                let nums = parse_f32_list(doc.get_attr(cid, "points").unwrap_or(""));
                let pts: Vec<(f32, f32)> = nums
                    .chunks_exact(2)
                    .filter_map(|c| Some(cctx.tx(*c.first()?, *c.get(1)?)))
                    .collect();
                accumulate_mask_subpaths(&[pts], rule, mask, w, h);
            }
            "path" => {
                let subs = parse_svg_paths(doc.get_attr(cid, "d").unwrap_or(""), cctx);
                let polys: Vec<Vec<(f32, f32)>> = subs.into_iter().map(|(p, _)| p).collect();
                accumulate_mask_subpaths(&polys, rule, mask, w, h);
            }
            _ => {}
        }
    }
}

fn paint_geometry(
    doc: &Document,
    tag: &str,
    cid: NodeId,
    ctx: SvgCtx,
    inv_w: [f32; 6],
    local_bbox: (f32, f32, f32, f32),
    fill: Option<&PaintSource>,
    stroke: Option<&PaintSource>,
    layer: &mut PremulLayer,
    clip: Option<&[f32]>,
) {
    match tag {
        "rect" => {
            let x = attr_f32(doc, cid, "x", 0.0);
            let y = attr_f32(doc, cid, "y", 0.0);
            let w = attr_f32(doc, cid, "width", 0.0);
            let h = attr_f32(doc, cid, "height", 0.0);
            if w <= 0.0 || h <= 0.0 {
                return;
            }
            let (rx, ry) = resolve_rect_radii(doc, cid, w, h);
            if ctx.is_axis_aligned_positive() && rx <= 1e-4 && ry <= 1e-4 {
                let (x0, y0) = ctx.tx(x, y);
                let (x1, y1) = ctx.tx(x + w, y + h);
                if let Some(src) = fill {
                    paint_axis_rect_fill(layer, x0, y0, x1, y1, src, inv_w, local_bbox, clip);
                }
                if let Some(src) = stroke {
                    paint_axis_rect_stroke(
                        layer, x0, y0, x1, y1, ctx.stroke_w_f32, src, inv_w, local_bbox, clip,
                    );
                }
            } else {
                let poly = rounded_rect_poly(ctx, x, y, w, h, rx, ry);
                paint_poly_fill_stroke(
                    layer, &[(poly, true)], ctx.fill_rule, ctx.stroke_w_f32,
                    fill, stroke, inv_w, local_bbox, clip,
                );
            }
        }
        "circle" => {
            let cx = attr_f32(doc, cid, "cx", 0.0);
            let cy = attr_f32(doc, cid, "cy", 0.0);
            let r_raw = attr_f32(doc, cid, "r", 0.0);
            if r_raw <= 0.0 {
                return;
            }
            if ctx.is_uniform_axis_aligned() {
                let (scx, scy) = ctx.tx(cx, cy);
                let sr = ctx.scale_axis(r_raw, false);
                if let Some(src) = fill {
                    paint_circle_aa(layer, scx, scy, sr, None, src, inv_w, local_bbox, clip);
                }
                if let Some(src) = stroke {
                    paint_circle_aa(
                        layer, scx, scy, sr, Some(ctx.stroke_w_f32), src, inv_w, local_bbox, clip,
                    );
                }
            } else {
                let pts = ellipse_poly(ctx, cx, cy, r_raw, r_raw);
                paint_poly_fill_stroke(
                    layer, &[(pts, true)], ctx.fill_rule, ctx.stroke_w_f32,
                    fill, stroke, inv_w, local_bbox, clip,
                );
            }
        }
        "ellipse" => {
            let cx = attr_f32(doc, cid, "cx", 0.0);
            let cy = attr_f32(doc, cid, "cy", 0.0);
            let rx = attr_f32(doc, cid, "rx", 0.0);
            let ry = attr_f32(doc, cid, "ry", 0.0);
            if rx <= 0.0 || ry <= 0.0 {
                return;
            }
            let pts = ellipse_poly(ctx, cx, cy, rx, ry);
            paint_poly_fill_stroke(
                layer, &[(pts, true)], ctx.fill_rule, ctx.stroke_w_f32,
                fill, stroke, inv_w, local_bbox, clip,
            );
        }
        "line" => {
            if let Some(src) = stroke {
                let p0 = ctx.tx(attr_f32(doc, cid, "x1", 0.0), attr_f32(doc, cid, "y1", 0.0));
                let p1 = ctx.tx(attr_f32(doc, cid, "x2", 0.0), attr_f32(doc, cid, "y2", 0.0));
                let st_polys = build_stroke_polys(&[(vec![p0, p1], false)], ctx.stroke_w_f32);
                paint_subpaths(layer, &st_polys, FillRule::NonZero, src, inv_w, local_bbox, clip);
            }
        }
        "polyline" | "polygon" => {
            let nums = parse_f32_list(doc.get_attr(cid, "points").unwrap_or(""));
            let pts: Vec<(f32, f32)> = nums
                .chunks_exact(2)
                .filter_map(|c| Some(ctx.tx(*c.first()?, *c.get(1)?)))
                .collect();
            let closed = tag == "polygon";
            paint_poly_fill_stroke(
                layer, &[(pts, closed)], ctx.fill_rule, ctx.stroke_w_f32,
                if closed { fill } else { None }, stroke, inv_w, local_bbox, clip,
            );
        }
        "path" => {
            let subs = parse_svg_paths(doc.get_attr(cid, "d").unwrap_or(""), ctx);
            paint_poly_fill_stroke(
                layer, &subs, ctx.fill_rule, ctx.stroke_w_f32,
                fill, stroke, inv_w, local_bbox, clip,
            );
        }
        _ => {}
    }
}

fn paint_poly_fill_stroke(
    layer: &mut PremulLayer,
    subs: &[(Vec<(f32, f32)>, bool)],
    fill_rule: FillRule,
    stroke_w: f32,
    fill: Option<&PaintSource>,
    stroke: Option<&PaintSource>,
    inv_w: [f32; 6],
    local_bbox: (f32, f32, f32, f32),
    clip: Option<&[f32]>,
) {
    if let Some(src) = fill {
        let polys: Vec<Vec<(f32, f32)>> = subs.iter().map(|(p, _)| p.clone()).collect();
        paint_subpaths(layer, &polys, fill_rule, src, inv_w, local_bbox, clip);
    }
    if let Some(src) = stroke {
        let st_polys = build_stroke_polys(subs, stroke_w);
        paint_subpaths(layer, &st_polys, FillRule::NonZero, src, inv_w, local_bbox, clip);
    }
}
