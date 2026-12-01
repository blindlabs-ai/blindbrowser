//! K3 CSS3 stacking contexts, shadow <style> scoping, overflow clipping, sticky & aspect-ratio.

use std::collections::HashSet;

use crate::css_cascade::{parse_stylesheet_v2, CssRuleV2, MediaEnv, PositionV2, StyleV2};
use crate::css_layout::{rect_intersect, ColorRgba, HitRegion, PaintCmd, RectU32};
use crate::css_text::{clip_text_to_width, text_width_px, truncate_text_ellipsis};
use crate::css_values::media_matches;
use crate::html_dom::{
    dom_shadow::is_connected_to_document, shadow_root_ancestor, Document, DomNodeRole, NodeId,
    NodeKind, MAX_DOM_DEPTH,
};

pub(crate) type StackPath = Vec<(i32, usize)>;

#[derive(Clone, Debug)]
pub(crate) struct FrameCtx {
    pub(crate) stack: StackPath,
    pub(crate) clip: Option<RectU32>,
    pub(crate) flow_cb: Option<RectU32>,
    pub(crate) ellipsis: bool,
    pub(crate) depth: usize,
    pub(crate) eff_opacity: f32,
    pub(crate) tx: i32,
    pub(crate) ty: i32,
    pub(crate) fixed_cb: Option<RectU32>,
    pub(crate) fixed_tx: i32,
    pub(crate) fixed_ty: i32,
}

impl FrameCtx {
    pub(crate) fn root() -> Self {
        Self {
            stack: Vec::new(),
            clip: None,
            flow_cb: None,
            ellipsis: false,
            depth: 0,
            eff_opacity: 1.0,
            tx: 0,
            ty: 0,
            fixed_cb: None,
            fixed_tx: 0,
            fixed_ty: 0,
        }
    }

    pub(crate) fn next_depth(&self) -> Self {
        Self {
            stack: self.stack.clone(),
            clip: self.clip,
            flow_cb: self.flow_cb,
            ellipsis: self.ellipsis,
            depth: self.depth.saturating_add(1),
            eff_opacity: self.eff_opacity,
            tx: self.tx,
            ty: self.ty,
            fixed_cb: self.fixed_cb,
            fixed_tx: self.fixed_tx,
            fixed_ty: self.fixed_ty,
        }
    }
}

pub(crate) fn establishes_stacking_context(st: &StyleV2) -> bool {
    !st.z_index_auto
        || matches!(st.position, PositionV2::Fixed | PositionV2::Sticky)
        || st.has_transform
        || st.opacity < 1.0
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

fn style_node_css(doc: &Document, style_id: NodeId) -> String {
    if let Some(node) = doc.node(style_id) {
        if let NodeKind::Element(el) = &node.kind {
            if node.children.is_empty() && !el.value.is_empty() {
                return el.value.clone();
            }
        }
    }
    doc.text_content(style_id)
}

fn custom_element_ancestor(doc: &Document, id: NodeId) -> Option<NodeId> {
    let mut cur = doc.node(id).and_then(|n| n.parent);
    let mut hops: usize = 0;
    while let Some(nid) = cur {
        if hops >= MAX_DOM_DEPTH {
            return None;
        }
        let Some(node) = doc.node(nid) else { break };
        if matches!(node.node_role, DomNodeRole::ShadowRoot { .. }) {
            return None;
        }
        if let NodeKind::Element(el) = &node.kind {
            if el.tag.contains('-') {
                return Some(nid);
            }
        }
        cur = node.parent;
        hops = hops.saturating_add(1);
    }
    None
}

fn style_media_matches(doc: &Document, style_id: NodeId, env: Option<&MediaEnv>) -> bool {
    let Some(m) = doc.get_attr(style_id, "media") else {
        return true;
    };
    let trimmed = m.trim();
    if trimmed.is_empty() {
        return true;
    }
    match env {
        Some(e) => media_matches(trimmed, e),
        None => !trimmed.eq_ignore_ascii_case("print"),
    }
}

pub(crate) fn collect_doc_style_nodes(doc: &Document) -> String {
    collect_doc_style_nodes_inner(doc, None)
}

pub(crate) fn collect_doc_style_nodes_for_env(doc: &Document, env: &MediaEnv) -> String {
    collect_doc_style_nodes_inner(doc, Some(env))
}

fn collect_doc_style_nodes_inner(doc: &Document, env: Option<&MediaEnv>) -> String {
    let mut out = String::new();
    for node in &doc.nodes {
        let NodeKind::Element(el) = &node.kind else { continue };
        if el.tag != "style" || doc.get_attr(node.id, "scoped").is_some() {
            continue;
        }
        if !style_media_matches(doc, node.id, env) {
            continue;
        }
        if doc.is_in_inert_template(node.id)
            || shadow_root_ancestor(doc, node.id).is_some()
            || !is_connected_to_document(doc, node.id)
            || custom_element_ancestor(doc, node.id).is_some()
        {
            continue;
        }
        out.push_str(&style_node_css(doc, node.id));
        out.push('\n');
    }
    out
}

fn collect_scoped_style_walk(
    doc: &Document,
    nid: NodeId,
    allow_unscoped: bool,
    depth: usize,
    env: Option<&MediaEnv>,
    css: &mut String,
) {
    if depth >= MAX_DOM_DEPTH {
        return;
    }
    let Some(node) = doc.node(nid) else { return };
    for &cid in &node.children {
        if is_shadow_boundary(doc, cid) || doc.is_template_fragment(cid) {
            continue;
        }
        if let Some(el) = doc.element(cid) {
            if el.tag == "template" {
                continue;
            }
            if el.tag == "style" && (allow_unscoped || doc.get_attr(cid, "scoped").is_some()) {
                if style_media_matches(doc, cid, env) {
                    css.push_str(&style_node_css(doc, cid));
                    css.push('\n');
                }
                continue;
            }
            if el.tag.contains('-') {
                continue;
            }
        }
        collect_scoped_style_walk(doc, cid, allow_unscoped, depth.saturating_add(1), env, css);
    }
}

pub(crate) fn collect_scoped_style_owners(doc: &Document) -> HashSet<NodeId> {
    let mut owners = HashSet::new();
    for (sr_id, _) in &doc.shadow_styles {
        owners.insert(*sr_id);
    }
    for (sr_id, sheets) in &doc.shadow_adopted_stylesheets {
        if !sheets.is_empty() {
            owners.insert(*sr_id);
        }
    }
    for node in &doc.nodes {
        let NodeKind::Element(el) = &node.kind else { continue };
        if el.tag != "style" || doc.is_in_inert_template(node.id) {
            continue;
        }
        let is_scoped = doc.get_attr(node.id, "scoped").is_some();
        let mut cur = node.parent;
        let mut hops: usize = 0;
        while let Some(pid) = cur {
            if hops >= MAX_DOM_DEPTH {
                break;
            }
            if is_shadow_boundary(doc, pid)
                || doc.element(pid).is_some_and(|e| e.tag.contains('-'))
            {
                owners.insert(pid);
                break;
            }
            if doc.is_template_fragment(pid)
                || doc.element(pid).is_some_and(|e| e.tag == "template")
            {
                break;
            }
            if is_scoped {
                owners.insert(pid);
            }
            cur = doc.node(pid).and_then(|n| n.parent);
            hops = hops.saturating_add(1);
        }
    }
    owners
}

pub(crate) fn collect_scoped_css_for_env(
    doc: &Document,
    scope_id: NodeId,
    env: &MediaEnv,
) -> String {
    if doc.node(scope_id).is_none() {
        return String::new();
    }
    let is_shadow = is_shadow_boundary(doc, scope_id);
    let is_custom = doc.element(scope_id).is_some_and(|e| e.tag.contains('-'));
    let mut css = String::new();
    for (sr_id, raw_css) in &doc.shadow_styles {
        if *sr_id == scope_id {
            css.push_str(raw_css);
            css.push('\n');
        }
    }
    collect_scoped_style_walk(doc, scope_id, is_shadow || is_custom, 0, Some(env), &mut css);
    for raw_css in doc.shadow_adopted_stylesheets(scope_id) {
        css.push_str(raw_css);
        css.push('\n');
    }
    css
}

pub(crate) fn collect_scoped_rules(
    doc: &Document,
    scope_id: NodeId,
    env: &MediaEnv,
) -> Vec<CssRuleV2> {
    let css = collect_scoped_css_for_env(doc, scope_id, env);
    if css.trim().is_empty() {
        Vec::new()
    } else {
        parse_stylesheet_v2(&css, env)
    }
}

fn is_single_compound_selector(sel: &str) -> bool {
    let mut paren: usize = 0;
    let mut bracket: usize = 0;
    for b in sel.trim().bytes() {
        match b {
            b'(' => paren = paren.saturating_add(1),
            b')' => paren = paren.saturating_sub(1),
            b'[' => bracket = bracket.saturating_add(1),
            b']' => bracket = bracket.saturating_sub(1),
            b'>' | b'+' | b'~' if paren == 0 && bracket == 0 => return false,
            _ if paren == 0 && bracket == 0 && b.is_ascii_whitespace() => return false,
            _ => {}
        }
    }
    true
}

pub(crate) fn collect_host_rules(sr_rules: &[CssRuleV2]) -> Vec<CssRuleV2> {
    sr_rules
        .iter()
        .filter(|r| {
            r.selector.trim_start().starts_with(":host") && is_single_compound_selector(&r.selector)
        })
        .cloned()
        .collect()
}

pub(crate) fn collect_slotted_rules(sr_rules: &[CssRuleV2]) -> Vec<CssRuleV2> {
    sr_rules
        .iter()
        .filter(|r| r.selector.contains("::slotted("))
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
        PaintCmd::DrawImage { rect, src, alt, radius, alpha } => {
            rect_intersect(rect, clip)
                .map(|r| PaintCmd::DrawImage { rect: r, src, alt, radius, alpha })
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

pub(crate) fn split_signed_u32(base: u32, delta: i32) -> (u32, i32) {
    let sum = i64::from(base).saturating_add(i64::from(delta));
    if sum < 0 {
        let neg = if sum < i64::from(i32::MIN) { i32::MIN } else { sum as i32 };
        (0, neg)
    } else {
        let pos = if sum > i64::from(u32::MAX) { u32::MAX } else { sum as u32 };
        (pos, 0)
    }
}

pub(crate) fn compute_transform_delta(bw: u32, bh: u32, st: &StyleV2) -> (i32, i32) {
    if !st.has_transform {
        return (0, 0);
    }
    let px_x = ((i64::from(bw).saturating_mul(i64::from(st.transform_tx_pct))) / 10000) as i32;
    let px_y = ((i64::from(bh).saturating_mul(i64::from(st.transform_ty_pct))) / 10000) as i32;
    (st.transform_tx.saturating_add(px_x), st.transform_ty.saturating_add(px_y))
}

pub(crate) fn is_offscreen_neg(sx: i32, sy: i32, w: u32, h: u32) -> bool {
    let x_off = sx < 0 && sx.saturating_add(i32::try_from(w).unwrap_or(i32::MAX)) <= 0;
    let y_off = sy < 0 && sy.saturating_add(i32::try_from(h).unwrap_or(i32::MAX)) <= 0;
    x_off || y_off
}

pub(crate) fn clip_signed_rect_to_u32(sx: i32, sy: i32, w: u32, h: u32) -> Option<RectU32> {
    if is_offscreen_neg(sx, sy, w, h) {
        return None;
    }
    let (rx, rw) = if sx < 0 {
        (0u32, w.saturating_sub(sx.unsigned_abs()))
    } else {
        (sx as u32, w)
    };
    let (ry, rh) = if sy < 0 {
        (0u32, h.saturating_sub(sy.unsigned_abs()))
    } else {
        (sy as u32, h)
    };
    Some(RectU32 { x: rx, y: ry, w: rw, h: rh })
}

pub(crate) fn scale_color_opacity(c: ColorRgba, eff_opacity: f32) -> Option<ColorRgba> {
    if c.a == 0 || eff_opacity <= 0.001 {
        return None;
    }
    if eff_opacity >= 0.999 {
        return Some(c);
    }
    let scaled = ((c.a as f32) * eff_opacity).round();
    if scaled <= 0.0 {
        return None;
    }
    let a = if scaled >= 255.0 { 255u8 } else { scaled as u8 };
    Some(ColorRgba { r: c.r, g: c.g, b: c.b, a })
}

pub(crate) fn apply_opacity_to_cmd(cmd: PaintCmd, eff_opacity: f32) -> Option<PaintCmd> {
    if eff_opacity <= 0.001 {
        return None;
    }
    if eff_opacity >= 0.999 {
        return Some(cmd);
    }
    match cmd {
        PaintCmd::FillRect { rect, color, radius } => {
            scale_color_opacity(color, eff_opacity)
                .map(|c| PaintCmd::FillRect { rect, color: c, radius })
        }
        PaintCmd::StrokeRect { rect, color, radius } => {
            scale_color_opacity(color, eff_opacity)
                .map(|c| PaintCmd::StrokeRect { rect, color: c, radius })
        }
        PaintCmd::TextRun { x, y, text, color, font_size, bold } => {
            scale_color_opacity(color, eff_opacity)
                .map(|c| PaintCmd::TextRun { x, y, text, color: c, font_size, bold })
        }
        PaintCmd::DrawImage { rect, src, alt, radius, alpha } => {
            if alpha == 0 {
                return None;
            }
            let op_u16 = (eff_opacity * 255.0).round() as u16;
            let scaled_a = ((u16::from(alpha) * op_u16 + 127) / 255) as u8;
            if scaled_a == 0 {
                None
            } else {
                Some(PaintCmd::DrawImage { rect, src, alt, radius, alpha: scaled_a })
            }
        }
    }
}
