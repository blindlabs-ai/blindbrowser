//! Inline SVG element compiler and scanline/line rasterizers lowering to Stage 1 PaintCmds.

use crate::css_layout::{ColorRgba, PaintCmd, RectU32};
use crate::html_dom::{Document, NodeId};
use crate::svg_parse::{
    attr_f32, mk_rect, parse_f32_list, parse_rotate_attr, parse_svg_paths, parse_viewbox,
    resolve_paint_attr, to_u32, SvgCtx, ViewBox,
};

pub fn compile_svg_element(doc: &Document, svg_id: NodeId, dst: RectU32) -> Vec<PaintCmd> {
    compile_svg_element_with_color(doc, svg_id, dst, ColorRgba::BLACK)
}

pub fn compile_svg_element_with_color(
    doc: &Document,
    svg_id: NodeId,
    dst: RectU32,
    current_color: ColorRgba,
) -> Vec<PaintCmd> {
    if dst.w == 0 || dst.h == 0 {
        return Vec::new();
    }
    let vb = doc.get_attr(svg_id, "viewbox").and_then(parse_viewbox).unwrap_or(ViewBox {
        min_x: 0.0,
        min_y: 0.0,
        width: attr_f32(doc, svg_id, "width", dst.w as f32).max(1.0),
        height: attr_f32(doc, svg_id, "height", dst.h as f32).max(1.0),
    });
    let scale = (dst.w as f32 / vb.width).min(dst.h as f32 / vb.height);
    let sw_raw = attr_f32(doc, svg_id, "stroke-width", 1.0);
    let root = SvgCtx {
        vb,
        dst,
        current_color,
        fill: resolve_paint_attr(doc, svg_id, "fill", Some(current_color), current_color),
        stroke: resolve_paint_attr(doc, svg_id, "stroke", None, current_color),
        stroke_w: (sw_raw * scale).round().max(1.0) as u32,
    };
    let mut out = Vec::new();
    compile_svg_children(doc, svg_id, svg_id, root, &mut out, 0, 0);
    out
}

fn apply_svg_transform(mut vb: ViewBox, raw: &str) -> ViewBox {
    for part in raw.split_inclusive(')') {
        let seg = part.trim();
        let Some((name_raw, args_raw)) = seg.split_once('(') else { continue };
        let name = name_raw.trim();
        let args = parse_f32_list(args_raw.trim_end_matches(')'));
        if name.eq_ignore_ascii_case("translate") {
            let tx = args.first().copied().unwrap_or(0.0);
            let ty = args.get(1).copied().unwrap_or(0.0);
            if tx.is_finite() && ty.is_finite() {
                vb.min_x -= tx;
                vb.min_y -= ty;
            }
        } else if name.eq_ignore_ascii_case("scale") {
            let sx = args.first().copied().unwrap_or(1.0);
            let sy = args.get(1).copied().unwrap_or(sx);
            if sx.is_finite() && sy.is_finite() && sx.abs() > 1e-6 && sy.abs() > 1e-6 {
                let (inv_x, inv_y) = (recip_f32(sx.abs()), recip_f32(sy.abs()));
                vb.min_x *= inv_x;
                vb.min_y *= inv_y;
                vb.width *= inv_x;
                vb.height *= inv_y;
            }
        }
    }
    vb
}

fn find_svg_id_in_subtree(
    doc: &Document,
    cur: NodeId,
    target_id: &str,
    depth: usize,
) -> Option<NodeId> {
    if depth > 32 {
        return None;
    }
    let node = doc.node(cur)?;
    for &cid in &node.children {
        if doc.get_attr(cid, "id") == Some(target_id) {
            return Some(cid);
        }
        if let Some(found) = find_svg_id_in_subtree(doc, cid, target_id, depth.saturating_add(1)) {
            return Some(found);
        }
    }
    None
}

fn compile_svg_children(
    doc: &Document,
    svg_root: NodeId,
    id: NodeId,
    parent: SvgCtx,
    out: &mut Vec<PaintCmd>,
    depth: usize,
    use_depth: usize,
) {
    if depth > 32 { return; }
    let Some(node) = doc.node(id) else { return };
    for &cid in &node.children {
        if doc.element(cid).is_some_and(|e| matches!(e.tag.as_str(), "defs" | "symbol")) {
            continue;
        }
        compile_svg_node(doc, svg_root, cid, parent, out, depth, use_depth);
    }
}

fn compile_svg_use(
    doc: &Document,
    svg_root: NodeId,
    cid: NodeId,
    ctx: SvgCtx,
    out: &mut Vec<PaintCmd>,
    depth: usize,
    use_depth: usize,
) {
    if use_depth >= 8 {
        return;
    }
    let href = doc.get_attr(cid, "href").or_else(|| doc.get_attr(cid, "xlink:href"));
    let Some(target) = href.and_then(|s| s.trim().strip_prefix('#')) else { return };
    if target.is_empty() {
        return;
    }
    let tid = find_svg_id_in_subtree(doc, svg_root, target, 0)
        .or_else(|| doc.get_element_by_id(target));
    let Some(tid) = tid else { return };
    if tid == cid {
        return;
    }
    let ux = attr_f32(doc, cid, "x", 0.0);
    let uy = attr_f32(doc, cid, "y", 0.0);
    let is_sym = doc.element(tid).is_some_and(|e| matches!(e.tag.as_str(), "symbol" | "svg"));
    if is_sym {
        if let Some(sym_vb) = doc.get_attr(tid, "viewbox").and_then(parse_viewbox) {
            let uw = attr_f32(doc, cid, "width", ctx.vb.width);
            let uh = attr_f32(doc, cid, "height", ctx.vb.height);
            let sym_dst = mk_rect(ctx.sx(ux), ctx.sy(uy), ctx.sw(uw), ctx.sh(uh));
            if sym_dst.w > 0 && sym_dst.h > 0 {
                let sym_ctx = SvgCtx { vb: sym_vb, dst: sym_dst, ..ctx };
                compile_svg_children(
                    doc,
                    svg_root,
                    tid,
                    sym_ctx,
                    out,
                    depth.saturating_add(1),
                    use_depth.saturating_add(1),
                );
            }
            return;
        }
        let mut sym_ctx = ctx;
        sym_ctx.vb.min_x -= ux;
        sym_ctx.vb.min_y -= uy;
        compile_svg_children(
            doc, svg_root, tid, sym_ctx, out, depth.saturating_add(1), use_depth.saturating_add(1),
        );
        return;
    }
    let mut uctx = ctx;
    uctx.vb.min_x -= ux;
    uctx.vb.min_y -= uy;
    compile_svg_node(
        doc, svg_root, tid, uctx, out, depth.saturating_add(1), use_depth.saturating_add(1),
    );
}

fn compile_svg_node(
    doc: &Document,
    svg_root: NodeId,
    cid: NodeId,
    parent: SvgCtx,
    out: &mut Vec<PaintCmd>,
    depth: usize,
    use_depth: usize,
) {
    if depth > 32 { return; }
    let Some(el) = doc.element(cid) else { return };
    let vb = doc
        .get_attr(cid, "transform")
        .map_or(parent.vb, |tf| apply_svg_transform(parent.vb, tf));
    let scale = (parent.dst.w as f32 / vb.width).min(parent.dst.h as f32 / vb.height);
    let sw_eff = if doc.get_attr(cid, "stroke-width").is_some() {
        (attr_f32(doc, cid, "stroke-width", 1.0) * scale).round().max(1.0) as u32
    } else {
        parent.stroke_w
    };
    let ctx = SvgCtx {
        vb,
        fill: resolve_paint_attr(doc, cid, "fill", parent.fill, parent.current_color),
        stroke: resolve_paint_attr(doc, cid, "stroke", parent.stroke, parent.current_color),
        stroke_w: sw_eff,
        ..parent
    };
    match el.tag.as_str() {
        "g" => compile_svg_children(
            doc, svg_root, cid, ctx, out, depth.saturating_add(1), use_depth,
        ),
        "use" => compile_svg_use(doc, svg_root, cid, ctx, out, depth, use_depth),
        "rect" => {
            let rect = mk_rect(
                ctx.sx(attr_f32(doc, cid, "x", 0.0)),
                ctx.sy(attr_f32(doc, cid, "y", 0.0)),
                ctx.sw(attr_f32(doc, cid, "width", 0.0)),
                ctx.sh(attr_f32(doc, cid, "height", 0.0)),
            );
            let radius = to_u32(ctx.sw(attr_f32(doc, cid, "rx", 0.0)));
            if let Some(c) = ctx.fill {
                out.push(PaintCmd::FillRect { rect, color: c, radius });
            }
            if let Some(c) = ctx.stroke {
                out.push(PaintCmd::StrokeRect { rect, color: c, radius });
            }
        }
        "circle" => {
            let cx = ctx.sx(attr_f32(doc, cid, "cx", 0.0));
            let cy = ctx.sy(attr_f32(doc, cid, "cy", 0.0));
            let r = ctx.sw(attr_f32(doc, cid, "r", 0.0)).max(1.0);
            let rect = mk_rect(cx - r, cy - r, r * 2.0, r * 2.0);
            let rad = to_u32(r);
            if let Some(c) = ctx.fill {
                out.push(PaintCmd::FillRect { rect, color: c, radius: rad });
            }
            if let Some(c) = ctx.stroke {
                out.push(PaintCmd::StrokeRect { rect, color: c, radius: rad });
            }
        }
        "ellipse" => {
            let cx = attr_f32(doc, cid, "cx", 0.0);
            let cy = attr_f32(doc, cid, "cy", 0.0);
            let rx = attr_f32(doc, cid, "rx", 0.0);
            let ry = attr_f32(doc, cid, "ry", 0.0);
            let rot_cs = doc
                .get_attr(cid, "transform")
                .and_then(parse_rotate_attr)
                .map(|(rad, rcx, rcy)| (rad.cos(), rad.sin(), rcx, rcy));
            const ELLIPSE_STEP_RAD: f32 = core::f32::consts::TAU * 0.05;
            let (dc, ds) = (ELLIPSE_STEP_RAD.cos(), ELLIPSE_STEP_RAD.sin());
            let (mut ux, mut uy) = (1.0f32, 0.0f32);
            let mut pts = [(0.0f32, 0.0f32); 20];
            for slot in pts.iter_mut() {
                let (mut px, mut py) = (cx + rx * ux, cy + ry * uy);
                if let Some((rc, rs, rcx, rcy)) = rot_cs {
                    let (dx, dy) = (px - rcx, py - rcy);
                    px = rcx + dx * rc - dy * rs;
                    py = rcy + dx * rs + dy * rc;
                }
                *slot = (ctx.sx(px), ctx.sy(py));
                let nx = ux * dc - uy * ds;
                let ny = ux * ds + uy * dc;
                ux = nx;
                uy = ny;
            }
            if let Some(c) = ctx.fill { raster_fill_poly(out, &pts, c, ctx.dst); }
            if let Some(c) = ctx.stroke {
                raster_stroke_poly(out, &pts, true, ctx.stroke_w, c, ctx.dst);
            }
        }
        "line" => {
            if let Some(c) = ctx.stroke.or(ctx.fill) {
                let p0 = (
                    ctx.sx(attr_f32(doc, cid, "x1", 0.0)),
                    ctx.sy(attr_f32(doc, cid, "y1", 0.0)),
                );
                let p1 = (
                    ctx.sx(attr_f32(doc, cid, "x2", 0.0)),
                    ctx.sy(attr_f32(doc, cid, "y2", 0.0)),
                );
                raster_line(out, p0, p1, ctx.stroke_w, c, ctx.dst);
            }
        }
        "polyline" | "polygon" => {
            let nums = parse_f32_list(doc.get_attr(cid, "points").unwrap_or(""));
            let pts: Vec<(f32, f32)> = nums
                .chunks_exact(2)
                .filter_map(|c| Some((ctx.sx(*c.first()?), ctx.sy(*c.get(1)?))))
                .collect();
            let closed = el.tag == "polygon";
            if closed {
                if let Some(c) = ctx.fill { raster_fill_poly(out, &pts, c, ctx.dst); }
            }
            if let Some(c) = ctx.stroke {
                raster_stroke_poly(out, &pts, closed, ctx.stroke_w, c, ctx.dst);
            }
        }
        "path" => {
            for (pts, closed) in parse_svg_paths(doc.get_attr(cid, "d").unwrap_or(""), ctx) {
                if let Some(c) = ctx.fill { raster_fill_poly(out, &pts, c, ctx.dst); }
                if let Some(c) = ctx.stroke {
                    raster_stroke_poly(out, &pts, closed, ctx.stroke_w, c, ctx.dst);
                }
            }
        }
        "text" => {
            let txt = doc.text_content(cid);
            let trimmed = txt.trim();
            if !trimmed.is_empty() {
                out.push(PaintCmd::TextRun {
                    x: to_u32(ctx.sx(attr_f32(doc, cid, "x", 0.0))),
                    y: to_u32(ctx.sy(attr_f32(doc, cid, "y", 0.0))),
                    text: trimmed.to_string(),
                    color: ctx.fill.unwrap_or(ctx.current_color),
                    font_size: to_u32(ctx.sh(attr_f32(doc, cid, "font-size", 14.0))).max(8),
                    bold: false,
                });
            }
        }
        _ => {}
    }
}

pub(crate) fn raster_stroke_poly(
    out: &mut Vec<PaintCmd>,
    pts: &[(f32, f32)],
    closed: bool,
    w: u32,
    c: ColorRgba,
    clip: RectU32,
) {
    for pair in pts.windows(2) {
        if let (Some(&p0), Some(&p1)) = (pair.first(), pair.get(1)) {
            raster_line(out, p0, p1, w, c, clip);
        }
    }
    if closed && pts.len() >= 2 {
        if let (Some(&p0), Some(&p1)) = (pts.last(), pts.first()) {
            raster_line(out, p0, p1, w, c, clip);
        }
    }
}

pub(crate) fn raster_line(
    out: &mut Vec<PaintCmd>,
    p0: (f32, f32),
    p1: (f32, f32),
    w: u32,
    c: ColorRgba,
    clip: RectU32,
) {
    let steps = ((p1.0 - p0.0).abs().max((p1.1 - p0.1).abs()).ceil() as u32)
        .min(clip.w.max(clip.h).max(1))
        .max(1);
    let (stride, thick, mut s) = ((steps >> 6).max(1), w.max(1), 0u32);
    let step_x = (p1.0 - p0.0) / (steps.max(1) as f32);
    let step_y = (p1.1 - p0.1) / (steps.max(1) as f32);
    let half = (thick as f32) * 0.5;
    while s <= steps {
        let rect = RectU32 {
            x: to_u32(p0.0 + step_x * (s as f32) - half),
            y: to_u32(p0.1 + step_y * (s as f32) - half),
            w: thick,
            h: thick,
        };
        out.push(PaintCmd::FillRect { rect, color: c, radius: 0 });
        s = s.saturating_add(stride);
    }
}

#[inline]
fn recip_f32(d: f32) -> f32 {
    let abs_d = d.abs();
    if abs_d <= 1e-12 || !abs_d.is_finite() {
        return 0.0;
    }
    let sign = d.to_bits() & 0x8000_0000;
    let mut y = f32::from_bits(0x7EEF_FFFFu32.saturating_sub(abs_d.to_bits()));
    y = y * (2.0f32 - abs_d * y);
    y = y * (2.0f32 - abs_d * y);
    y = y * (2.0f32 - abs_d * y);
    f32::from_bits(y.to_bits() | sign)
}

pub(crate) fn raster_fill_poly(
    out: &mut Vec<PaintCmd>,
    pts: &[(f32, f32)],
    c: ColorRgba,
    clip: RectU32,
) {
    if pts.len() < 3 { return; }
    let (mut min_y, mut max_y) = (clip.y.saturating_add(clip.h) as f32, clip.y as f32);
    for &(_, py) in pts {
        min_y = min_y.min(py);
        max_y = max_y.max(py);
    }
    let y0 = to_u32(min_y).max(clip.y);
    let y1 = to_u32(max_y).min(clip.y.saturating_add(clip.h));
    let step = (y1.saturating_sub(y0) >> 6).max(1);
    let mut xs_buf = [0.0f32; 64];
    for scan in 0..=64u32 {
        let y = y0.saturating_add(scan.saturating_mul(step));
        if y > y1 { break; }
        let fy = y as f32 + 0.5;
        let mut x_cnt = 0usize;
        for idx in 0..pts.len() {
            let nxt = if idx.saturating_add(1) < pts.len() { idx.saturating_add(1) } else { 0 };
            let (Some(&(ax, ay)), Some(&(bx, by))) = (pts.get(idx), pts.get(nxt)) else { continue };
            if (ay <= fy && by > fy) || (by <= fy && ay > fy) {
                let dy = by - ay;
                if dy != 0.0 && x_cnt < xs_buf.len() {
                    if let Some(slot) = xs_buf.get_mut(x_cnt) {
                        *slot = ax + ((fy - ay) * recip_f32(dy)) * (bx - ax);
                        x_cnt = x_cnt.saturating_add(1);
                    }
                }
            }
        }
        for i in 1..x_cnt {
            let Some(&key) = xs_buf.get(i) else { break };
            let mut j = i;
            while j > 0 {
                let prev = j.saturating_sub(1);
                let Some(&pv) = xs_buf.get(prev) else { break };
                if pv.total_cmp(&key).is_le() { break; }
                if let Some(dst) = xs_buf.get_mut(j) { *dst = pv; }
                j = prev;
            }
            if let Some(dst) = xs_buf.get_mut(j) { *dst = key; }
        }
        for pair in xs_buf[..x_cnt].chunks_exact(2) {
            if let (Some(&lx), Some(&rx)) = (pair.first(), pair.get(1)) {
                let sx = to_u32(lx).max(clip.x);
                let ex = to_u32(rx).min(clip.x.saturating_add(clip.w));
                if ex > sx {
                    let rect = RectU32 { x: sx, y, w: ex.saturating_sub(sx), h: step };
                    out.push(PaintCmd::FillRect { rect, color: c, radius: 0 });
                }
            }
        }
    }
}
