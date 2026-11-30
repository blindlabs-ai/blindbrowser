//! K3 CSS3 stacking contexts, shadow <style> scoping, overflow clipping, sticky & aspect-ratio.

use crate::css_cascade::{parse_stylesheet_v2, CssRuleV2, MediaEnv, PositionV2, StyleV2};
use crate::css_layout::{rect_intersect, HitRegion, PaintCmd, RectU32};
use crate::css_text::{clip_text_to_width, text_width_px, truncate_text_ellipsis};
use crate::html_dom::{Document, DomNodeRole, NodeId, NodeKind};

pub(crate) type StackPath = Vec<(i32, usize)>;

#[derive(Clone, Debug)]
pub(crate) struct FrameCtx {
    pub(crate) stack: StackPath,
    pub(crate) clip: Option<RectU32>,
    pub(crate) flow_cb: Option<RectU32>,
    pub(crate) ellipsis: bool,
    pub(crate) depth: usize,
}

impl FrameCtx {
    pub(crate) fn root() -> Self {
        Self { stack: Vec::new(), clip: None, flow_cb: None, ellipsis: false, depth: 0 }
    }

    pub(crate) fn next_depth(&self) -> Self {
        Self {
            stack: self.stack.clone(),
            clip: self.clip,
            flow_cb: self.flow_cb,
            ellipsis: self.ellipsis,
            depth: self.depth.saturating_add(1),
        }
    }
}

pub(crate) fn establishes_stacking_context(st: &StyleV2) -> bool {
    !st.z_index_auto
        || matches!(st.position, PositionV2::Fixed | PositionV2::Sticky)
        || st.has_transform
}

pub(crate) fn is_shadow_boundary(doc: &Document, id: NodeId) -> bool {
    if doc.node(id).is_some_and(|n| matches!(n.node_role, DomNodeRole::ShadowRoot { .. })) {
        return true;
    }
    let Some(el) = doc.element(id) else { return false };
    matches!(el.tag.as_str(), "#shadow-root" | "shadow-root")
        || doc.get_attr(id, "shadowrootmode").is_some()
        || doc.get_attr(id, "shadowroot").is_some()
        || doc.get_attr(id, "data-shadow-root").is_some()
}

pub(crate) fn collect_doc_style_nodes(doc: &Document) -> String {
    let mut out = String::new();
    for node in &doc.nodes {
        let NodeKind::Element(el) = &node.kind else { continue };
        if el.tag != "style" || doc.get_attr(node.id, "scoped").is_some() {
            continue;
        }
        let parent_is_doc = match node.parent.and_then(|p| doc.node(p)) {
            None => true,
            Some(pn) => match &pn.kind {
                NodeKind::Document => true,
                NodeKind::Element(pe) => matches!(pe.tag.as_str(), "html" | "head" | "body"),
                NodeKind::Text(_) | NodeKind::Comment(_) => false,
            },
        };
        if parent_is_doc {
            out.push_str(&doc.text_content(node.id));
            out.push('\n');
        }
    }
    out
}

pub(crate) fn collect_scoped_rules(
    doc: &Document,
    scope_id: NodeId,
    env: &MediaEnv,
) -> Vec<CssRuleV2> {
    let Some(node) = doc.node(scope_id) else { return Vec::new() };
    let is_shadow = is_shadow_boundary(doc, scope_id);
    let is_custom = doc.element(scope_id).is_some_and(|e| e.tag.contains('-'));
    let mut css = String::new();
    for (sr_id, raw_css) in &doc.shadow_styles {
        if *sr_id == scope_id {
            css.push_str(raw_css);
            css.push('\n');
        }
    }
    for &cid in &node.children {
        let Some(el) = doc.element(cid) else { continue };
        if el.tag == "style"
            && (is_shadow || is_custom || doc.get_attr(cid, "scoped").is_some())
        {
            css.push_str(&doc.text_content(cid));
            css.push('\n');
        }
    }
    if css.trim().is_empty() {
        Vec::new()
    } else {
        parse_stylesheet_v2(&css, env)
    }
}

pub(crate) fn collect_host_rules(sr_rules: &[CssRuleV2]) -> Vec<CssRuleV2> {
    sr_rules
        .iter()
        .filter(|r| r.selector.trim_start().starts_with(":host"))
        .cloned()
        .collect()
}

pub(crate) fn clip_paint_cmd(cmd: PaintCmd, clip: RectU32, ellipsis: bool) -> Option<PaintCmd> {
    match cmd {
        PaintCmd::FillRect { rect, color, radius } => {
            rect_intersect(rect, clip).map(|r| PaintCmd::FillRect { rect: r, color, radius })
        }
        PaintCmd::StrokeRect { rect, color, radius } => {
            rect_intersect(rect, clip).map(|r| PaintCmd::StrokeRect { rect: r, color, radius })
        }
        PaintCmd::DrawImage { rect, src, alt, radius } => {
            rect_intersect(rect, clip).map(|r| PaintCmd::DrawImage { rect: r, src, alt, radius })
        }
        PaintCmd::TextRun { x, y, text, color, font_size, bold } => {
            let clip_r = clip.x.saturating_add(clip.w);
            let clip_b = clip.y.saturating_add(clip.h);
            if x >= clip_r || y >= clip_b || y.saturating_add(font_size) <= clip.y {
                return None;
            }
            let avail = clip_r.saturating_sub(x);
            let out_text = if text_width_px(&text, font_size, bold) > avail {
                if ellipsis {
                    truncate_text_ellipsis(&text, font_size, bold, avail)
                } else {
                    clip_text_to_width(&text, font_size, bold, avail)
                }
            } else {
                text
            };
            if out_text.is_empty() {
                None
            } else {
                Some(PaintCmd::TextRun { x, y, text: out_text, color, font_size, bold })
            }
        }
    }
}

pub(crate) fn clip_hit_region(hit: HitRegion, clip: RectU32) -> Option<HitRegion> {
    let r = rect_intersect(RectU32 { x: hit.x, y: hit.y, w: hit.w, h: hit.h }, clip)?;
    Some(HitRegion { node_id: hit.node_id, x: r.x, y: r.y, w: r.w, h: r.h, role: hit.role })
}

pub(crate) fn apply_aspect_ratio(
    st: &StyleV2,
    fw: u32,
    fh: u32,
    ch_plus_vp: u32,
    aw: u32,
    bw: u32,
) -> (u32, u32) {
    let Some((ar_w, ar_h)) = st.aspect_ratio else { return (fw, fh) };
    if ar_w == 0 || ar_h == 0 {
        return (fw, fh);
    }
    if st.height.is_none() && fw > 0 {
        let ratio_h = (u64::from(fw).saturating_mul(u64::from(ar_h)) / u64::from(ar_w)) as u32;
        let out_h = if st.overflow_hidden {
            ratio_h.max(st.min_height.unwrap_or(0))
        } else {
            ratio_h.max(ch_plus_vp).max(st.min_height.unwrap_or(0))
        };
        return (fw, out_h);
    }
    if st.width.is_none() {
        if let Some(eh) = st.height {
            let mut ratio_w =
                (u64::from(eh).saturating_mul(u64::from(ar_w)) / u64::from(ar_h)) as u32;
            if let Some(mx) = st.max_width { ratio_w = ratio_w.min(mx); }
            if let Some(mn) = st.min_width { ratio_w = ratio_w.max(mn); }
            return (ratio_w.min(bw).min(aw), fh);
        }
    }
    (fw, fh)
}

pub(crate) fn resolve_sticky_pos(
    bx: u32,
    by: u32,
    bw: u32,
    bh: u32,
    cb: RectU32,
    st: &StyleV2,
    scroll_y: u32,
) -> (u32, u32) {
    let mut sx = bx;
    let mut sy = by;
    if let Some(t) = st.top {
        let target_y = if t >= 0 {
            scroll_y.saturating_add(t as u32)
        } else {
            scroll_y.saturating_sub(t.unsigned_abs())
        };
        let max_y = cb.y.saturating_add(cb.h).saturating_sub(bh).max(by);
        sy = by.max(target_y).min(max_y);
    }
    if let Some(l) = st.left {
        let target_x = if l >= 0 { l as u32 } else { 0 };
        let max_x = cb.x.saturating_add(cb.w).saturating_sub(bw).max(bx);
        sx = bx.max(target_x).min(max_x);
    }
    (sx, sy)
}

pub(crate) fn add_i32_u32(base: u32, delta: i32) -> u32 {
    if delta >= 0 {
        base.saturating_add(delta as u32)
    } else {
        base.saturating_sub(delta.unsigned_abs())
    }
}

pub(crate) fn apply_transform_offset(bx: u32, by: u32, bw: u32, bh: u32, st: &StyleV2) -> (u32, u32) {
    if !st.has_transform {
        return (bx, by);
    }
    let px_x = ((i64::from(bw).saturating_mul(i64::from(st.transform_tx_pct))) / 10000) as i32;
    let px_y = ((i64::from(bh).saturating_mul(i64::from(st.transform_ty_pct))) / 10000) as i32;
    (
        add_i32_u32(bx, st.transform_tx.saturating_add(px_x)),
        add_i32_u32(by, st.transform_ty.saturating_add(px_y)),
    )
}
