//! Inline SVG element compiler and unified nonzero/evenodd scanline & RGBA rasterizers.

use crate::css_cascade::{DisplayV2, StyleV2};
use crate::css_layout::{ColorRgba, PaintCmd, RectU32};
use crate::css_props::parse_color;
use crate::html5_tree::parse_html5;
use crate::html_dom::{Document, NodeId, NodeKind};
use crate::svg_parse::{
    attr_f32, inline_style_prop, is_svg_display_none, is_svg_visibility_hidden, mk_rect,
    mul_affine, parse_f32_list, parse_preserve_aspect_ratio, parse_svg_paths, parse_svg_transform,
    parse_viewbox, resolve_fill_rule, resolve_opacity_f32, resolve_paint_attr_styled,
    resolve_stroke_width_opt, resolve_svg_font_bold, resolve_svg_font_size, scale_color_alpha,
    svg_prop_str, to_u32, DominantBaseline, FillRule, PreserveAspectRatio, SvgCtx, TextAnchor,
    ViewBox, AFFINE_IDENTITY,
};

const FO_DEFAULT_TEXT_COLOR: ColorRgba = ColorRgba { r: 0x1e, g: 0x29, b: 0x3b, a: 255 };
const FO_MAX_DEPTH: usize = 32;

#[derive(Clone, Copy, PartialEq, Eq)]
enum FoTextAlign {
    Left,
    Center,
    Right,
}

struct FoLine {
    text: String,
    color: ColorRgba,
    font_size: f32,
    bold: bool,
    bg: Option<ColorRgba>,
    align: FoTextAlign,
}

struct FoStyle {
    color: ColorRgba,
    font_size: f32,
    bold: bool,
    align: FoTextAlign,
    span_bg: Option<ColorRgba>,
}

struct FoCollect {
    lines: Vec<FoLine>,
    cur_text: String,
    cur_color: ColorRgba,
    cur_fs: f32,
    cur_bold: bool,
    cur_align: FoTextAlign,
    cur_bg: Option<ColorRgba>,
    pending_space: bool,
}

impl FoCollect {
    fn new(color: ColorRgba, font_size: f32, bold: bool, align: FoTextAlign) -> Self {
        Self {
            lines: Vec::new(),
            cur_text: String::new(),
            cur_color: color,
            cur_fs: font_size,
            cur_bold: bold,
            cur_align: align,
            cur_bg: None,
            pending_space: false,
        }
    }

    fn push_text(&mut self, raw: &str, st: &FoStyle) {
        for ch in raw.chars() {
            if ch.is_ascii_whitespace() {
                if !self.cur_text.is_empty() {
                    self.pending_space = true;
                }
                continue;
            }
            if self.cur_text.is_empty() {
                self.cur_color = st.color;
                self.cur_fs = st.font_size;
                self.cur_bold = st.bold;
                self.cur_align = st.align;
                self.cur_bg = st.span_bg;
            } else if self.pending_space {
                self.cur_text.push(' ');
            }
            self.pending_space = false;
            self.cur_text.push(ch);
        }
    }

    fn flush_line(&mut self) {
        if !self.cur_text.is_empty() {
            self.lines.push(FoLine {
                text: core::mem::take(&mut self.cur_text),
                color: self.cur_color,
                font_size: self.cur_fs,
                bold: self.cur_bold,
                bg: self.cur_bg,
                align: self.cur_align,
            });
            self.cur_bg = None;
        }
        self.pending_space = false;
    }
}

fn is_fo_skip_tag(tag: &str) -> bool {
    ["style", "script", "template", "noscript", "title", "desc", "defs", "head"]
        .iter()
        .any(|t| tag.eq_ignore_ascii_case(t))
}

fn is_fo_block_tag(tag: &str) -> bool {
    [
        "div", "p", "li", "tr", "h1", "h2", "h3", "h4", "h5", "h6", "pre", "blockquote",
        "section", "article", "header", "footer",
    ]
    .iter()
    .any(|t| tag.eq_ignore_ascii_case(t))
}

fn is_fo_hidden(doc: &Document, id: NodeId, styles: Option<&[StyleV2]>) -> bool {
    is_svg_display_none(doc, id)
        || is_svg_visibility_hidden(doc, id)
        || styles.and_then(|s| s.get(id)).is_some_and(|st| st.display == DisplayV2::None)
        || resolve_opacity_f32(doc, id, "opacity", 1.0) <= 0.0
}

fn resolve_fo_color(
    doc: &Document,
    id: NodeId,
    styles: Option<&[StyleV2]>,
    fallback: ColorRgba,
) -> ColorRgba {
    if let Some(c) = inline_style_prop(doc, id, "color").and_then(parse_color).filter(|c| c.a > 0) {
        return c;
    }
    if let Some(c) = styles.and_then(|s| s.get(id)).map(|s| s.color).filter(|c| c.a > 0) {
        return c;
    }
    fallback
}

fn resolve_fo_bg(doc: &Document, id: NodeId, styles: Option<&[StyleV2]>) -> Option<ColorRgba> {
    let inline = inline_style_prop(doc, id, "background-color")
        .or_else(|| inline_style_prop(doc, id, "background"))
        .and_then(parse_color)
        .filter(|c| c.a > 0);
    inline.or_else(|| styles.and_then(|s| s.get(id)).map(|s| s.background).filter(|c| c.a > 0))
}

fn resolve_fo_align(doc: &Document, id: NodeId, parent: FoTextAlign) -> FoTextAlign {
    match inline_style_prop(doc, id, "text-align") {
        Some(v) if v.eq_ignore_ascii_case("left") || v.eq_ignore_ascii_case("start") => {
            FoTextAlign::Left
        }
        Some(v) if v.eq_ignore_ascii_case("right") || v.eq_ignore_ascii_case("end") => {
            FoTextAlign::Right
        }
        Some(v) if v.eq_ignore_ascii_case("center") => FoTextAlign::Center,
        _ => parent,
    }
}

fn push_clipped_text_run(
    out: &mut Vec<PaintCmd>,
    tx: f32,
    ty: f32,
    w: f32,
    fh: f32,
    text: String,
    color: ColorRgba,
    font_size: u32,
    bold: bool,
    dst: RectU32,
) {
    let dx0 = dst.x as f32;
    let dy0 = dst.y as f32;
    let dx1 = dst.x.saturating_add(dst.w) as f32;
    let dy1 = dst.y.saturating_add(dst.h) as f32;
    if tx + w > dx0 && tx < dx1 && ty + fh > dy0 && ty <= dy1 {
        out.push(PaintCmd::TextRun { x: to_u32(tx), y: to_u32(ty), text, color, font_size, bold });
    }
}

fn collect_fo_children(
    doc: &Document,
    id: NodeId,
    styles: Option<&[StyleV2]>,
    st: &FoStyle,
    col: &mut FoCollect,
    box_bg: &mut Option<ColorRgba>,
    depth: usize,
) {
    if depth > FO_MAX_DEPTH {
        return;
    }
    let Some(node) = doc.node(id) else { return };
    for &cid in &node.children {
        let Some(cn) = doc.node(cid) else { continue };
        match &cn.kind {
            NodeKind::Text(t) => col.push_text(t, st),
            NodeKind::Element(el) => {
                if is_fo_skip_tag(el.tag.as_str()) || is_fo_hidden(doc, cid, styles) {
                    continue;
                }
                if el.tag.eq_ignore_ascii_case("br") {
                    col.flush_line();
                    continue;
                }
                let is_block = is_fo_block_tag(el.tag.as_str());
                if is_block {
                    col.flush_line();
                }
                let elem_bg = resolve_fo_bg(doc, cid, styles);
                let span_bg = if is_block {
                    if box_bg.is_none() {
                        *box_bg = elem_bg;
                    }
                    st.span_bg
                } else {
                    elem_bg.or(st.span_bg)
                };
                let next_st = FoStyle {
                    color: resolve_fo_color(doc, cid, styles, st.color),
                    font_size: resolve_svg_font_size(doc, cid, st.font_size),
                    bold: resolve_svg_font_bold(doc, cid, st.bold),
                    align: resolve_fo_align(doc, cid, st.align),
                    span_bg,
                };
                collect_fo_children(
                    doc,
                    cid,
                    styles,
                    &next_st,
                    col,
                    box_bg,
                    depth.saturating_add(1),
                );
                if is_block {
                    col.flush_line();
                }
            }
            _ => {}
        }
    }
}

fn compile_svg_foreign_object(
    doc: &Document,
    cid: NodeId,
    ctx: SvgCtx,
    styles: Option<&[StyleV2]>,
    out: &mut Vec<PaintCmd>,
) {
    let (bx, by) = ctx.tx(attr_f32(doc, cid, "x", 0.0), attr_f32(doc, cid, "y", 0.0));
    let bw = ctx.scale_axis(attr_f32(doc, cid, "width", 0.0), false);
    let bh = ctx.scale_axis(attr_f32(doc, cid, "height", 0.0), true);
    let has_box = bw.is_finite() && bh.is_finite() && bw > 0.0 && bh > 0.0;
    let base_color = if ctx.current_color.a > 0 { ctx.current_color } else { FO_DEFAULT_TEXT_COLOR };
    let root_color = resolve_fo_color(doc, cid, styles, base_color);
    let default_align = if svg_prop_str(doc, cid, "text-anchor")
        .is_some_and(|v| v.eq_ignore_ascii_case("start"))
    {
        FoTextAlign::Left
    } else if ctx.text_anchor == TextAnchor::End {
        FoTextAlign::Right
    } else if has_box || ctx.text_anchor == TextAnchor::Middle {
        FoTextAlign::Center
    } else {
        FoTextAlign::Left
    };
    let root_st = FoStyle {
        color: root_color,
        font_size: ctx.font_size,
        bold: ctx.font_bold,
        align: resolve_fo_align(doc, cid, default_align),
        span_bg: None,
    };
    let mut box_bg = resolve_fo_bg(doc, cid, styles);
    let mut col = FoCollect::new(root_st.color, root_st.font_size, root_st.bold, root_st.align);
    collect_fo_children(doc, cid, styles, &root_st, &mut col, &mut box_bg, 0);
    col.flush_line();
    if col.lines.is_empty() {
        return;
    }
    if has_box {
        if let Some(bg) = box_bg.map(|c| scale_color_alpha(c, ctx.opacity)).filter(|c| c.a > 0) {
            if let Some(rect) = clip_rect_f32_to_dst(bx, by, bw, bh, ctx.dst) {
                out.push(PaintCmd::FillRect { rect, color: bg, radius: 0 });
            }
        }
    }
    let total_h: f32 = col
        .lines
        .iter()
        .map(|ln| {
            let fs = to_u32(ctx.scale_axis(ln.font_size, true)).max(8) as f32;
            (fs * 1.2).max(fs + 2.0)
        })
        .sum();
    let mut cur_y = if has_box { by + ((bh - total_h) * 0.5).max(0.0) } else { by };
    for ln in col.lines {
        let fs = to_u32(ctx.scale_axis(ln.font_size, true)).max(8);
        let fh = fs as f32;
        let line_h = (fh * 1.2).max(fh + 2.0);
        let w = crate::css_text::text_width_px(&ln.text, fs, ln.bold) as f32;
        let tx = match ln.align {
            FoTextAlign::Left => bx,
            FoTextAlign::Center => {
                if has_box {
                    bx + ((bw - w) * 0.5).max(0.0)
                } else {
                    bx
                }
            }
            FoTextAlign::Right => {
                if has_box {
                    bx + (bw - w).max(0.0)
                } else {
                    bx - w
                }
            }
        };
        if let Some(bg) = ln.bg.map(|c| scale_color_alpha(c, ctx.opacity)).filter(|c| c.a > 0) {
            if let Some(rect) =
                clip_rect_f32_to_dst(tx - 2.0, cur_y - 1.0, w + 4.0, fh + 2.0, ctx.dst)
            {
                out.push(PaintCmd::FillRect { rect, color: bg, radius: 0 });
            }
        }
        let color = scale_color_alpha(ln.color, ctx.opacity);
        if color.a > 0 {
            push_clipped_text_run(out, tx, cur_y, w, fh, ln.text, color, fs, ln.bold, ctx.dst);
        }
        cur_y += line_h;
    }
}

fn get_preserve_aspect_ratio_attr(doc: &Document, id: NodeId) -> PreserveAspectRatio {
    doc.get_attr(id, "preserveaspectratio")
        .or_else(|| doc.get_attr(id, "preserveAspectRatio"))
        .map(parse_preserve_aspect_ratio)
        .unwrap_or_default()
}

fn clip_rect_u32(r: RectU32, clip: RectU32) -> Option<RectU32> {
    let x0 = r.x.max(clip.x);
    let y0 = r.y.max(clip.y);
    let x1 = r.x.saturating_add(r.w).min(clip.x.saturating_add(clip.w));
    let y1 = r.y.saturating_add(r.h).min(clip.y.saturating_add(clip.h));
    (x1 > x0 && y1 > y0).then_some(RectU32 {
        x: x0,
        y: y0,
        w: x1.saturating_sub(x0),
        h: y1.saturating_sub(y0),
    })
}

fn clip_rect_f32_to_dst(x: f32, y: f32, w: f32, h: f32, dst: RectU32) -> Option<RectU32> {
    if !x.is_finite()
        || !y.is_finite()
        || !w.is_finite()
        || !h.is_finite()
        || w <= 0.0
        || h <= 0.0
    {
        return None;
    }
    let dx0 = dst.x as f32;
    let dy0 = dst.y as f32;
    let dx1 = dst.x.saturating_add(dst.w) as f32;
    let dy1 = dst.y.saturating_add(dst.h) as f32;
    let cx0 = x.max(dx0);
    let cy0 = y.max(dy0);
    let cx1 = (x + w).min(dx1);
    let cy1 = (y + h).min(dy1);
    if cx1 <= cx0 || cy1 <= cy0 {
        return None;
    }
    let rw = to_u32(cx1 - cx0);
    let rh = to_u32(cy1 - cy0);
    (rw > 0 && rh > 0).then_some(RectU32 { x: to_u32(cx0), y: to_u32(cy0), w: rw, h: rh })
}

pub fn compile_svg_element(doc: &Document, svg_id: NodeId, dst: RectU32) -> Vec<PaintCmd> {
    compile_svg_element_with_color(doc, svg_id, dst, ColorRgba::BLACK)
}

pub fn compile_svg_element_with_color(
    doc: &Document,
    svg_id: NodeId,
    dst: RectU32,
    current_color: ColorRgba,
) -> Vec<PaintCmd> {
    compile_svg_element_styled(doc, svg_id, dst, current_color, None)
}

pub fn compile_svg_element_styled(
    doc: &Document,
    svg_id: NodeId,
    dst: RectU32,
    current_color: ColorRgba,
    styles: Option<&[StyleV2]>,
) -> Vec<PaintCmd> {
    if dst.w == 0 || dst.h == 0 || is_svg_display_none(doc, svg_id) {
        return Vec::new();
    }
    let vb = doc
        .get_attr(svg_id, "viewbox")
        .or_else(|| doc.get_attr(svg_id, "viewBox"))
        .and_then(parse_viewbox)
        .unwrap_or(ViewBox {
            min_x: 0.0,
            min_y: 0.0,
            width: attr_f32(doc, svg_id, "width", dst.w as f32).max(1.0),
            height: attr_f32(doc, svg_id, "height", dst.h as f32).max(1.0),
        });
    let transform = doc
        .get_attr(svg_id, "transform")
        .map_or(AFFINE_IDENTITY, parse_svg_transform);
    let root_st = styles.and_then(|s| s.get(svg_id));
    let eff_cur = root_st.map_or(current_color, |s| s.color);
    let sw_raw = resolve_stroke_width_opt(doc, svg_id, root_st, true).unwrap_or(1.0);
    let par = get_preserve_aspect_ratio_attr(doc, svg_id);
    let mut root = SvgCtx::with_viewbox(
        vb,
        dst,
        (dst.x as f32, dst.y as f32, dst.w as f32, dst.h as f32),
        par,
        transform,
        eff_cur,
        resolve_paint_attr_styled(doc, svg_id, "fill", Some(eff_cur), eff_cur, root_st, true),
        resolve_paint_attr_styled(doc, svg_id, "stroke", None, eff_cur, root_st, true),
        sw_raw,
        resolve_fill_rule(doc, svg_id, FillRule::NonZero),
        resolve_opacity_f32(doc, svg_id, "opacity", 1.0),
    )
    .inherit_text_style(doc, svg_id);
    if sw_raw <= 0.0 {
        root.stroke_w = 0;
    }
    let mut out = Vec::new();
    compile_svg_children(doc, svg_id, svg_id, root, styles, &mut out, 0, 0);
    out
}

pub fn rasterize_svg_rgba(svg_xml: &str, width: u32, height: u32) -> Option<(u32, u32, Vec<u8>)> {
    if width == 0 || height == 0 {
        return None;
    }
    let doc = parse_html5(svg_xml);
    let svg_id = doc.nodes.iter().find_map(|n| match &n.kind {
        NodeKind::Element(el) if el.tag == "svg" => Some(n.id),
        _ => None,
    })?;
    rasterize_svg_element_rgba(&doc, svg_id, width, height, ColorRgba::BLACK)
}

pub fn rasterize_svg_element_rgba(
    doc: &Document,
    svg_id: NodeId,
    width: u32,
    height: u32,
    current_color: ColorRgba,
) -> Option<(u32, u32, Vec<u8>)> {
    crate::render::svg_scene::render_svg_element_rgba(doc, svg_id, width, height, current_color)
}

pub fn rasterize_svg_element_rgba_styled(
    doc: &Document,
    svg_id: NodeId,
    width: u32,
    height: u32,
    current_color: ColorRgba,
    styles: Option<&[StyleV2]>,
) -> Option<(u32, u32, Vec<u8>)> {
    crate::render::svg_scene::render_svg_element_rgba_styled(
        doc,
        svg_id,
        width,
        height,
        current_color,
        styles,
    )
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
    styles: Option<&[StyleV2]>,
    out: &mut Vec<PaintCmd>,
    depth: usize,
    use_depth: usize,
) {
    if depth > 32 {
        return;
    }
    let Some(node) = doc.node(id) else { return };
    for &cid in &node.children {
        if doc.element(cid).is_some_and(|e| matches!(e.tag.as_str(), "defs" | "symbol")) {
            continue;
        }
        compile_svg_node(doc, svg_root, cid, parent, styles, out, depth, use_depth);
    }
}

fn compile_svg_use(
    doc: &Document,
    svg_root: NodeId,
    cid: NodeId,
    ctx: SvgCtx,
    styles: Option<&[StyleV2]>,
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
    let mut shifted = ctx;
    if ux != 0.0 || uy != 0.0 {
        shifted.transform = mul_affine(ctx.transform, [1.0, 0.0, 0.0, 1.0, ux, uy]);
    }
    let is_sym = doc.element(tid).is_some_and(|e| matches!(e.tag.as_str(), "symbol" | "svg"));
    if is_sym {
        if let Some(sym_vb) = doc
            .get_attr(tid, "viewbox")
            .or_else(|| doc.get_attr(tid, "viewBox"))
            .and_then(parse_viewbox)
        {
            let uw = attr_f32(doc, cid, "width", ctx.vb.width);
            let uh = attr_f32(doc, cid, "height", ctx.vb.height);
            let (ox, oy) = ctx.tx(ux, uy);
            let sw = ctx.scale_axis(uw, false);
            let sh = ctx.scale_axis(uh, true);
            if let Some(sym_dst) = clip_rect_f32_to_dst(ox, oy, sw, sh, ctx.dst) {
                let mut sym_ctx = SvgCtx::with_viewbox(
                    sym_vb,
                    sym_dst,
                    (ox, oy, sw, sh),
                    get_preserve_aspect_ratio_attr(doc, tid),
                    AFFINE_IDENTITY,
                    ctx.current_color,
                    ctx.fill,
                    ctx.stroke,
                    1.0,
                    ctx.fill_rule,
                    ctx.opacity,
                )
                .with_parent_text(ctx);
                sym_ctx.stroke_w = ctx.stroke_w;
                compile_svg_children(
                    doc, svg_root, tid, sym_ctx, styles, out,
                    depth.saturating_add(1), use_depth.saturating_add(1),
                );
            }
            return;
        }
        compile_svg_children(
            doc, svg_root, tid, shifted, styles, out,
            depth.saturating_add(1), use_depth.saturating_add(1),
        );
        return;
    }
    compile_svg_node(
        doc, svg_root, tid, shifted, styles, out,
        depth.saturating_add(1), use_depth.saturating_add(1),
    );
}

fn ellipse_points(ctx: SvgCtx, cx: f32, cy: f32, rx: f32, ry: f32) -> [(f32, f32); 24] {
    const STEP_RAD: f32 = core::f32::consts::TAU / 24.0;
    let (dc, ds) = (STEP_RAD.cos(), STEP_RAD.sin());
    let (mut ux, mut uy) = (1.0f32, 0.0f32);
    let mut pts = [(0.0f32, 0.0f32); 24];
    for slot in pts.iter_mut() {
        *slot = ctx.tx(cx + rx * ux, cy + ry * uy);
        let nx = ux * dc - uy * ds;
        let ny = ux * ds + uy * dc;
        ux = nx;
        uy = ny;
    }
    pts
}

fn compile_svg_node(
    doc: &Document,
    svg_root: NodeId,
    cid: NodeId,
    parent: SvgCtx,
    styles: Option<&[StyleV2]>,
    out: &mut Vec<PaintCmd>,
    depth: usize,
    use_depth: usize,
) {
    if depth > 32 || is_svg_display_none(doc, cid) {
        return;
    }
    let Some(el) = doc.element(cid) else { return };
    let node_st = styles.and_then(|s| s.get(cid));
    let eff_cur = node_st.map_or(parent.current_color, |s| s.color);
    let transform = doc
        .get_attr(cid, "transform")
        .map_or(parent.transform, |tf| mul_affine(parent.transform, parse_svg_transform(tf)));
    let scale_x = (transform[0] * transform[0] + transform[1] * transform[1]).sqrt();
    let vb_scale = parent.stroke_vb_scale() * scale_x.max(1e-4);
    let raw_sw_opt = resolve_stroke_width_opt(doc, cid, node_st, false);
    let sw_eff = if let Some(raw_sw) = raw_sw_opt {
        if raw_sw <= 0.0 {
            0
        } else {
            (raw_sw * vb_scale).round().max(1.0) as u32
        }
    } else {
        parent.stroke_w
    };
    let op_mul = parent.opacity * resolve_opacity_f32(doc, cid, "opacity", 1.0);
    let eff_opacity = op_mul.min(1.0).max(0.0);
    let ctx = SvgCtx {
        transform,
        current_color: eff_cur,
        fill: resolve_paint_attr_styled(doc, cid, "fill", parent.fill, eff_cur, node_st, false),
        stroke: resolve_paint_attr_styled(
            doc, cid, "stroke", parent.stroke, eff_cur, node_st, false,
        ),
        stroke_w: sw_eff,
        fill_rule: resolve_fill_rule(doc, cid, parent.fill_rule),
        opacity: eff_opacity,
        ..parent
    }
    .inherit_text_style(doc, cid);
    let hidden = is_svg_visibility_hidden(doc, cid);
    let eff_fill = ctx.fill.map(|c| scale_color_alpha(c, ctx.opacity)).filter(|c| c.a > 0);
    let eff_stroke = if ctx.stroke_w == 0 {
        None
    } else {
        ctx.stroke.map(|c| scale_color_alpha(c, ctx.opacity)).filter(|c| c.a > 0)
    };

    match el.tag.as_str() {
        "g" => compile_svg_children(
            doc, svg_root, cid, ctx, styles, out, depth.saturating_add(1), use_depth,
        ),
        "svg" => {
            if cid != svg_root {
                if let Some(nested_vb) = doc
                    .get_attr(cid, "viewbox")
                    .or_else(|| doc.get_attr(cid, "viewBox"))
                    .and_then(parse_viewbox)
                {
                    let (ox, oy) = ctx.tx(
                        attr_f32(doc, cid, "x", 0.0),
                        attr_f32(doc, cid, "y", 0.0),
                    );
                    let nw = ctx.scale_axis(attr_f32(doc, cid, "width", ctx.vb.width), false);
                    let nh = ctx.scale_axis(attr_f32(doc, cid, "height", ctx.vb.height), true);
                    if let Some(nested_dst) = clip_rect_f32_to_dst(ox, oy, nw, nh, ctx.dst) {
                        let mut nested_ctx = SvgCtx::with_viewbox(
                            nested_vb,
                            nested_dst,
                            (ox, oy, nw, nh),
                            get_preserve_aspect_ratio_attr(doc, cid),
                            AFFINE_IDENTITY,
                            ctx.current_color,
                            ctx.fill,
                            ctx.stroke,
                            raw_sw_opt.unwrap_or(1.0),
                            ctx.fill_rule,
                            ctx.opacity,
                        )
                        .with_parent_text(ctx);
                        if raw_sw_opt.is_none() {
                            nested_ctx.stroke_w = ctx.stroke_w;
                        } else if raw_sw_opt.is_some_and(|w| w <= 0.0) {
                            nested_ctx.stroke_w = 0;
                        }
                        compile_svg_children(
                            doc, svg_root, cid, nested_ctx, styles, out,
                            depth.saturating_add(1), use_depth,
                        );
                    }
                    return;
                }
            }
            compile_svg_children(
                doc, svg_root, cid, ctx, styles, out, depth.saturating_add(1), use_depth,
            );
        }
        "use" => compile_svg_use(doc, svg_root, cid, ctx, styles, out, depth, use_depth),
        "rect" if !hidden => {
            let x = attr_f32(doc, cid, "x", 0.0);
            let y = attr_f32(doc, cid, "y", 0.0);
            let w = attr_f32(doc, cid, "width", 0.0);
            let h = attr_f32(doc, cid, "height", 0.0);
            if ctx.is_axis_aligned_positive() {
                let (ox, oy) = ctx.tx(x, y);
                let rw = ctx.scale_axis(w, false);
                let rh = ctx.scale_axis(h, true);
                if let Some(rect) = clip_rect_f32_to_dst(ox, oy, rw, rh, ctx.dst) {
                    let radius = to_u32(ctx.scale_axis(attr_f32(doc, cid, "rx", 0.0), false));
                    if let Some(c) = eff_fill {
                        out.push(PaintCmd::FillRect { rect, color: c, radius });
                    }
                    if let Some(c) = eff_stroke {
                        out.push(PaintCmd::StrokeRect { rect, color: c, radius });
                    }
                }
            } else {
                let poly = [
                    ctx.tx(x, y),
                    ctx.tx(x + w, y),
                    ctx.tx(x + w, y + h),
                    ctx.tx(x, y + h),
                ];
                if let Some(c) = eff_fill {
                    raster_fill_poly(out, &poly, c, ctx.dst);
                }
                if let Some(c) = eff_stroke {
                    raster_stroke_poly(out, &poly, true, ctx.stroke_w, c, ctx.dst);
                }
            }
        }
        "circle" if !hidden => {
            let cx = attr_f32(doc, cid, "cx", 0.0);
            let cy = attr_f32(doc, cid, "cy", 0.0);
            let r_raw = attr_f32(doc, cid, "r", 0.0);
            let (scx, scy) = ctx.tx(cx, cy);
            let r = ctx.scale_axis(r_raw, false).max(1.0);
            let (x0, y0, x1, y1) = (scx - r, scy - r, scx + r, scy + r);
            let in_bounds = x0 >= ctx.dst.x as f32
                && y0 >= ctx.dst.y as f32
                && x1 <= ctx.dst.x.saturating_add(ctx.dst.w) as f32
                && y1 <= ctx.dst.y.saturating_add(ctx.dst.h) as f32;
            if ctx.is_uniform_axis_aligned() && in_bounds {
                let rect = mk_rect(x0, y0, r * 2.0, r * 2.0);
                let rad = to_u32(r);
                if let Some(c) = eff_fill {
                    out.push(PaintCmd::FillRect { rect, color: c, radius: rad });
                }
                if let Some(c) = eff_stroke {
                    out.push(PaintCmd::StrokeRect { rect, color: c, radius: rad });
                }
            } else {
                let pts = ellipse_points(ctx, cx, cy, r_raw, r_raw);
                if let Some(c) = eff_fill {
                    raster_fill_poly(out, &pts, c, ctx.dst);
                }
                if let Some(c) = eff_stroke {
                    raster_stroke_poly(out, &pts, true, ctx.stroke_w, c, ctx.dst);
                }
            }
        }
        "ellipse" if !hidden => {
            let cx = attr_f32(doc, cid, "cx", 0.0);
            let cy = attr_f32(doc, cid, "cy", 0.0);
            let rx = attr_f32(doc, cid, "rx", 0.0);
            let ry = attr_f32(doc, cid, "ry", 0.0);
            let pts = ellipse_points(ctx, cx, cy, rx, ry);
            if let Some(c) = eff_fill {
                raster_fill_poly(out, &pts, c, ctx.dst);
            }
            if let Some(c) = eff_stroke {
                raster_stroke_poly(out, &pts, true, ctx.stroke_w, c, ctx.dst);
            }
        }
        "line" if !hidden => {
            if let Some(c) = eff_stroke.or(eff_fill) {
                let p0 = ctx.tx(attr_f32(doc, cid, "x1", 0.0), attr_f32(doc, cid, "y1", 0.0));
                let p1 = ctx.tx(attr_f32(doc, cid, "x2", 0.0), attr_f32(doc, cid, "y2", 0.0));
                raster_line(out, p0, p1, ctx.stroke_w, c, ctx.dst);
            }
        }
        "polyline" | "polygon" if !hidden => {
            let nums = parse_f32_list(doc.get_attr(cid, "points").unwrap_or(""));
            let pts: Vec<(f32, f32)> = nums
                .chunks_exact(2)
                .filter_map(|c| Some(ctx.tx(*c.first()?, *c.get(1)?)))
                .collect();
            let closed = el.tag == "polygon";
            if closed {
                if let Some(c) = eff_fill {
                    raster_fill_subpaths(out, &[pts.clone()], ctx.fill_rule, c, ctx.dst);
                }
            }
            if let Some(c) = eff_stroke {
                raster_stroke_poly(out, &pts, closed, ctx.stroke_w, c, ctx.dst);
            }
        }
        "path" if !hidden => {
            let subpaths = parse_svg_paths(doc.get_attr(cid, "d").unwrap_or(""), ctx);
            if let Some(c) = eff_fill {
                let polys: Vec<Vec<(f32, f32)>> =
                    subpaths.iter().map(|(pts, _)| pts.clone()).collect();
                raster_fill_subpaths(out, &polys, ctx.fill_rule, c, ctx.dst);
            }
            if let Some(c) = eff_stroke {
                for (pts, closed) in &subpaths {
                    raster_stroke_poly(out, pts, *closed, ctx.stroke_w, c, ctx.dst);
                }
            }
        }
        "text" if !hidden => {
            let txt = doc.text_content(cid);
            let trimmed = txt.trim();
            if !trimmed.is_empty() {
                let (tx, ty) = ctx.tx(attr_f32(doc, cid, "x", 0.0), attr_f32(doc, cid, "y", 0.0));
                let fs = to_u32(ctx.scale_axis(ctx.font_size, true)).max(8);
                let fh = fs as f32;
                let w = crate::css_text::text_width_px(trimmed, fs, ctx.font_bold) as f32;
                let aligned_tx = match ctx.text_anchor {
                    TextAnchor::Start => tx,
                    TextAnchor::Middle => tx - w * 0.5,
                    TextAnchor::End => tx - w,
                };
                let aligned_ty = match ctx.dominant_baseline {
                    DominantBaseline::Central | DominantBaseline::Middle => ty - fh * 0.5,
                    DominantBaseline::Hanging => ty,
                    DominantBaseline::Auto => ty - fh * 0.8,
                };
                push_clipped_text_run(
                    out,
                    aligned_tx,
                    aligned_ty,
                    w,
                    fh,
                    trimmed.to_string(),
                    eff_fill.unwrap_or(ctx.current_color),
                    fs,
                    ctx.font_bold,
                    ctx.dst,
                );
            }
        }
        "foreignObject" | "foreignobject" if !hidden => {
            compile_svg_foreign_object(doc, cid, ctx, styles, out);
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
    if c.a == 0
        || clip.w == 0
        || clip.h == 0
        || !p0.0.is_finite()
        || !p0.1.is_finite()
        || !p1.0.is_finite()
        || !p1.1.is_finite()
    {
        return;
    }
    let thick = w.max(1);
    let half = (thick as f32) * 0.5;
    let (min_x, max_x) = (p0.0.min(p1.0), p0.0.max(p1.0));
    let (min_y, max_y) = (p0.1.min(p1.1), p0.1.max(p1.1));
    if max_x - half + (thick as f32) <= clip.x as f32
        || min_x - half >= clip.x.saturating_add(clip.w) as f32
        || max_y - half + (thick as f32) <= clip.y as f32
        || min_y - half >= clip.y.saturating_add(clip.h) as f32
    {
        return;
    }
    if (p1.0 - p0.0).abs() < 0.5 || (p1.1 - p0.1).abs() < 0.5 {
        let x0 = to_u32(min_x - half);
        let x1 = to_u32(max_x - half).saturating_add(thick);
        let y0 = to_u32(min_y - half);
        let y1 = to_u32(max_y - half).saturating_add(thick);
        let raw = RectU32 {
            x: x0,
            y: y0,
            w: x1.saturating_sub(x0).max(thick),
            h: y1.saturating_sub(y0).max(thick),
        };
        if let Some(rect) = clip_rect_u32(raw, clip) {
            out.push(PaintCmd::FillRect { rect, color: c, radius: 0 });
        }
        return;
    }
    let steps = ((p1.0 - p0.0).abs().max((p1.1 - p0.1).abs()).ceil() as u32)
        .min(clip.w.max(clip.h).max(1))
        .max(1);
    let (stride, mut s) = ((steps >> 7).max(1), 0u32);
    let step_x = (p1.0 - p0.0) / (steps.max(1) as f32);
    let step_y = (p1.1 - p0.1) / (steps.max(1) as f32);
    let mut prev: Option<RectU32> = None;
    while s <= steps {
        let raw = RectU32 {
            x: to_u32(p0.0 + step_x * (s as f32) - half),
            y: to_u32(p0.1 + step_y * (s as f32) - half),
            w: thick,
            h: thick,
        };
        if let Some(rect) = clip_rect_u32(raw, clip) {
            if prev != Some(rect) {
                out.push(PaintCmd::FillRect { rect, color: c, radius: 0 });
                prev = Some(rect);
            }
        }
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
    if pts.len() < 3 {
        return;
    }
    raster_fill_subpaths(out, &[pts.to_vec()], FillRule::NonZero, c, clip);
}

fn push_row_span(spans: &mut Vec<(u32, u32)>, lx: f32, rx: f32, clip: RectU32) {
    let sx = to_u32(lx).max(clip.x);
    let ex = to_u32(rx).min(clip.x.saturating_add(clip.w));
    if ex > sx {
        if let Some(last) = spans.last_mut() {
            if sx <= last.1 {
                last.1 = last.1.max(ex);
                return;
            }
        }
        spans.push((sx, ex));
    }
}

fn coalesce_scanline_rows(
    out: &mut Vec<PaintCmd>,
    active: &mut Vec<(u32, u32, u32)>,
    next_active: &mut Vec<(u32, u32, u32)>,
    row_spans: &[(u32, u32)],
    y: u32,
    c: ColorRgba,
) {
    next_active.clear();
    let (mut ai, mut ri) = (0usize, 0usize);
    while ai < active.len() && ri < row_spans.len() {
        let (ax, ae, ay0) = active[ai];
        let (rx, re) = row_spans[ri];
        if (ax, ae) == (rx, re) {
            next_active.push((ax, ae, ay0));
            ai = ai.saturating_add(1);
            ri = ri.saturating_add(1);
        } else if (ax, ae) < (rx, re) {
            out.push(PaintCmd::FillRect {
                rect: RectU32 { x: ax, y: ay0, w: ae.saturating_sub(ax), h: y.saturating_sub(ay0) },
                color: c,
                radius: 0,
            });
            ai = ai.saturating_add(1);
        } else {
            next_active.push((rx, re, y));
            ri = ri.saturating_add(1);
        }
    }
    while ai < active.len() {
        let (ax, ae, ay0) = active[ai];
        out.push(PaintCmd::FillRect {
            rect: RectU32 { x: ax, y: ay0, w: ae.saturating_sub(ax), h: y.saturating_sub(ay0) },
            color: c,
            radius: 0,
        });
        ai = ai.saturating_add(1);
    }
    while ri < row_spans.len() {
        let (rx, re) = row_spans[ri];
        next_active.push((rx, re, y));
        ri = ri.saturating_add(1);
    }
    core::mem::swap(active, next_active);
}

pub(crate) fn raster_fill_subpaths(
    out: &mut Vec<PaintCmd>,
    subpaths: &[Vec<(f32, f32)>],
    fill_rule: FillRule,
    c: ColorRgba,
    clip: RectU32,
) {
    if c.a == 0 || clip.w == 0 || clip.h == 0 {
        return;
    }
    let (mut min_x, mut max_x) = (clip.x.saturating_add(clip.w) as f32, clip.x as f32);
    let (mut min_y, mut max_y) = (clip.y.saturating_add(clip.h) as f32, clip.y as f32);
    let mut has_poly = false;
    for pts in subpaths {
        if pts.len() < 3 {
            continue;
        }
        has_poly = true;
        for &(px, py) in pts {
            min_x = min_x.min(px);
            max_x = max_x.max(px);
            min_y = min_y.min(py);
            max_y = max_y.max(py);
        }
    }
    if !has_poly || max_x <= clip.x as f32 || min_x >= clip.x.saturating_add(clip.w) as f32 {
        return;
    }
    let y0 = to_u32(min_y).max(clip.y);
    let y1 = to_u32(max_y.ceil()).min(clip.y.saturating_add(clip.h));
    if y1 <= y0 {
        return;
    }
    let mut crossings: Vec<(f32, i8)> = Vec::new();
    let mut row_spans: Vec<(u32, u32)> = Vec::new();
    let mut active: Vec<(u32, u32, u32)> = Vec::new();
    let mut next_active: Vec<(u32, u32, u32)> = Vec::new();
    for y in y0..y1 {
        let fy = y as f32 + 0.5;
        crossings.clear();
        row_spans.clear();
        for pts in subpaths {
            if pts.len() < 3 {
                continue;
            }
            for idx in 0..pts.len() {
                let nxt = if idx.saturating_add(1) < pts.len() { idx.saturating_add(1) } else { 0 };
                let (Some(&(ax, ay)), Some(&(bx, by))) = (pts.get(idx), pts.get(nxt)) else {
                    continue;
                };
                let (up, down) = (ay <= fy && by > fy, by <= fy && ay > fy);
                if up || down {
                    let dy = by - ay;
                    if dy != 0.0 {
                        let x = ax + ((fy - ay) * recip_f32(dy)) * (bx - ax);
                        crossings.push((x, if up { 1 } else { -1 }));
                    }
                }
            }
        }
        crate::util_sort::sort_stable_by(&mut crossings, |a, b| a.0.total_cmp(&b.0));
        match fill_rule {
            FillRule::EvenOdd => {
                for pair in crossings.chunks_exact(2) {
                    if let (Some(&(lx, _)), Some(&(rx, _))) = (pair.first(), pair.get(1)) {
                        push_row_span(&mut row_spans, lx, rx, clip);
                    }
                }
            }
            FillRule::NonZero => {
                let mut winding = 0i32;
                let mut span_start = 0.0f32;
                for &(x, dir) in &crossings {
                    let prev = winding;
                    winding = winding.saturating_add(i32::from(dir));
                    if prev == 0 && winding != 0 {
                        span_start = x;
                    } else if prev != 0 && winding == 0 {
                        push_row_span(&mut row_spans, span_start, x, clip);
                    }
                }
            }
        }
        coalesce_scanline_rows(out, &mut active, &mut next_active, &row_spans, y, c);
    }
    for (ax, ae, ay0) in active {
        out.push(PaintCmd::FillRect {
            rect: RectU32 { x: ax, y: ay0, w: ae.saturating_sub(ax), h: y1.saturating_sub(ay0) },
            color: c,
            radius: 0,
        });
    }
}
