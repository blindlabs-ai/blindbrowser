//! CSS3 cascade engine: StyleV2 computation, specificity ordering, !important, and defaults.

pub use crate::css_selectors::{
    selector_matches_in_scope, selector_matches_v2, selector_specificity, MediaEnv, Specificity,
};
pub use crate::css_values::{
    eval_length_px, parse_stylesheet_v2, resolve_var_expr, CssDeclV2, CssRuleV2,
};

use crate::constants::dom_css::{INLINE_HTML_TAGS, NON_VISUAL_HTML_TAGS};
use crate::css_apply_v2::apply_decl_v2;
use crate::css_layout::ColorRgba;
use crate::css_values::parse_decls_v2;
use crate::html_dom::{Document, NodeId};
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DisplayV2 { Block, Inline, InlineBlock, Flex, Grid, Table, TableRow, TableCell, None }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PositionV2 { Static, Relative, Absolute, Fixed, Sticky }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextAlign { Left, Center, Right }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FlexDirV2 { Row, Column }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum JustifyV2 { Start, Center, End, SpaceBetween, SpaceAround }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AlignV2 { Start, Center, End, Stretch }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GridTrack { Px(u32), Pct(u32), Fr(u32) }

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StyleV2 {
    pub display: DisplayV2,
    pub inline_flex: bool,
    pub position: PositionV2,
    pub top: Option<i32>,
    pub left: Option<i32>,
    pub right: Option<i32>,
    pub bottom: Option<i32>,
    pub z_index: i32,
    pub z_index_auto: bool,
    pub flex_dir: FlexDirV2,
    pub flex_wrap: bool,
    pub flex_grow: u32,
    pub flex_shrink: u32,
    pub flex_basis: Option<u32>,
    pub justify: JustifyV2,
    pub align: AlignV2,
    pub row_gap: u32,
    pub col_gap: u32,
    pub grid_cols: Vec<GridTrack>,
    pub grid_col_span: u32,
    pub margin: [u32; 4],
    pub margin_auto_x: bool,
    pub margin_left_auto: bool,
    pub margin_right_auto: bool,
    pub padding: [u32; 4],
    pub width: Option<u32>,
    pub fit_content: bool,
    pub height: Option<u32>,
    pub max_width: Option<u32>,
    pub min_width: Option<u32>,
    pub min_height: Option<u32>,
    pub aspect_ratio: Option<(u32, u32)>,
    pub overflow_hidden: bool,
    pub text_ellipsis: bool,
    pub transform_tx: i32,
    pub transform_ty: i32,
    pub transform_tx_pct: i32,
    pub transform_ty_pct: i32,
    pub has_transform: bool,
    pub background: ColorRgba,
    pub bg_clip_text: bool,
    pub color: ColorRgba,
    pub border_color: Option<ColorRgba>,
    pub border_radius: u32,
    pub font_size: u32,
    pub line_height: u32,
    pub line_height_mult: Option<u16>,
    pub font_bold: bool,
    pub text_align: TextAlign,
    pub preserve_newlines: bool,
    pub nowrap: bool,
    pub custom_vars: BTreeMap<String, String>,
}

impl Default for StyleV2 {
    fn default() -> Self {
        Self {
            display: DisplayV2::Block, inline_flex: false, position: PositionV2::Static,
            top: None, left: None, right: None, bottom: None, z_index: 0, z_index_auto: true,
            flex_dir: FlexDirV2::Row, flex_wrap: false, flex_grow: 0, flex_shrink: 1,
            flex_basis: None, justify: JustifyV2::Start, align: AlignV2::Stretch,
            row_gap: 0, col_gap: 0, grid_cols: Vec::new(), grid_col_span: 1,
            margin: [0; 4], margin_auto_x: false, margin_left_auto: false, margin_right_auto: false,
            padding: [0; 4], width: None, fit_content: false, height: None, max_width: None,
            min_width: None, min_height: None, aspect_ratio: None, overflow_hidden: false,
            text_ellipsis: false, transform_tx: 0, transform_ty: 0, transform_tx_pct: 0,
            transform_ty_pct: 0, has_transform: false, background: ColorRgba::TRANSPARENT,
            bg_clip_text: false, color: ColorRgba::BLACK, border_color: None, border_radius: 0,
            font_size: 16, line_height: 22, line_height_mult: None, font_bold: false,
            text_align: TextAlign::Left, preserve_newlines: false, nowrap: false,
            custom_vars: BTreeMap::new(),
        }
    }
}

pub fn compute_style_v2(
    doc: &Document,
    id: NodeId,
    parent: &StyleV2,
    rules: &[CssRuleV2],
    pw: u32,
    ph: u32,
    env: &MediaEnv,
) -> StyleV2 {
    compute_style_v2_in_scope(doc, id, parent, rules, (pw, ph), env, None)
}

pub fn compute_style_v2_in_scope(
    doc: &Document,
    id: NodeId,
    parent: &StyleV2,
    rules: &[CssRuleV2],
    parent_sz: (u32, u32),
    env: &MediaEnv,
    scope_root: Option<NodeId>,
) -> StyleV2 {
    compute_style_v2_full(doc, id, parent, rules, &[], None, parent_sz, env, scope_root)
}

pub(crate) fn compute_style_v2_full(
    doc: &Document,
    id: NodeId,
    parent: &StyleV2,
    rules: &[CssRuleV2],
    host_rules: &[CssRuleV2],
    slotted: Option<(&[CssRuleV2], NodeId)>,
    parent_sz: (u32, u32),
    env: &MediaEnv,
    scope_root: Option<NodeId>,
) -> StyleV2 {
    let (pw, ph) = parent_sz;
    let tag = doc.element(id).map(|e| e.tag.as_str()).unwrap_or("");
    let mut st = default_style_v2(doc, id, tag, parent);
    let (mut norm, mut imp) = (Vec::new(), Vec::new());
    for (ord, r) in host_rules.iter().enumerate() {
        if selector_matches_in_scope(doc, id, &r.selector, env, Some(id)) {
            for d in &r.decls {
                if d.important { imp.push((1u8, r.specificity, ord, d)); }
                else { norm.push((0u8, r.specificity, ord, d)); }
            }
        }
    }
    if let Some((slotted_rules, sr_id)) = slotted {
        for (ord, r) in slotted_rules.iter().enumerate() {
            if selector_matches_in_scope(doc, id, &r.selector, env, Some(sr_id)) {
                for d in &r.decls {
                    if d.important { imp.push((1u8, r.specificity, ord, d)); }
                    else { norm.push((0u8, r.specificity, ord, d)); }
                }
            }
        }
    }
    for (ord, r) in rules.iter().enumerate() {
        if selector_matches_in_scope(doc, id, &r.selector, env, scope_root) {
            for d in &r.decls {
                if d.important { imp.push((0u8, r.specificity, ord, d)); }
                else { norm.push((1u8, r.specificity, ord, d)); }
            }
        }
    }
    norm.sort_by_key(|(orig, s, o, _)| (*orig, *s, *o));
    imp.sort_by_key(|(orig, s, o, _)| (*orig, *s, *o));
    let inline = doc.element(id).map(|e| parse_decls_v2(&e.inline_style)).unwrap_or_default();
    let mut ordered: Vec<CssDeclV2> = norm.into_iter().map(|(_, _, _, d)| d.clone()).collect();
    ordered.extend(inline.iter().filter(|d| !d.important).cloned());
    ordered.extend(imp.into_iter().map(|(_, _, _, d)| d.clone()));
    ordered.extend(inline.into_iter().filter(|d| d.important));
    for d in &ordered {
        if d.prop.starts_with("--") {
            st.custom_vars.insert(d.prop.clone(), d.val.clone());
        }
    }
    let mut var_snap = st.custom_vars.clone();
    for d in &ordered {
        if d.prop.starts_with("--") && d.val.contains("var(") {
            let saved = match parent.custom_vars.get(&d.prop) {
                Some(pv) => var_snap.insert(d.prop.clone(), pv.clone()),
                None => var_snap.remove(&d.prop),
            };
            let resolved = resolve_var_expr(&d.val, &var_snap, 0);
            if let Some(old) = saved {
                var_snap.insert(d.prop.clone(), old);
            } else {
                var_snap.remove(&d.prop);
            }
            st.custom_vars.insert(d.prop.clone(), resolved);
        }
    }
    for d in &ordered {
        if !d.prop.starts_with("--") {
            let val = resolve_var_expr(&d.val, &st.custom_vars, 0);
            apply_decl_v2(&mut st, &d.prop, &val, pw, ph, env);
        }
    }
    if doc.get_attr(id, "hidden").is_some()
        || doc.is_in_inert_template(id)
        || (st.width == Some(1) && st.height == Some(1))
    {
        st.display = DisplayV2::None;
    }
    st
}

fn default_style_v2(doc: &Document, id: NodeId, tag: &str, p: &StyleV2) -> StyleV2 {
    let mut st = StyleV2 {
        color: p.color, font_size: p.font_size, line_height: p.line_height,
        line_height_mult: p.line_height_mult, font_bold: p.font_bold, text_align: p.text_align,
        preserve_newlines: p.preserve_newlines, nowrap: p.nowrap,
        custom_vars: p.custom_vars.clone(),
        ..StyleV2::default()
    };
    if doc.get_attr(id, "hidden").is_some() || doc.is_in_inert_template(id) {
        st.display = DisplayV2::None;
        return st;
    }
    if NON_VISUAL_HTML_TAGS.contains(&tag) {
        st.display = DisplayV2::None;
        return st;
    }
    if INLINE_HTML_TAGS.contains(&tag) {
        st.display = DisplayV2::Inline;
        return st;
    }
    match tag {
        "template" => {
            if doc.get_attr(id, "shadowrootmode").is_none()
                && doc.get_attr(id, "shadowroot").is_none()
            {
                st.display = DisplayV2::None;
            }
        }
        "svg" => {
            st.display = DisplayV2::InlineBlock;
        }
        "pre" => {
            st.display = DisplayV2::Block;
            st.preserve_newlines = true;
        }
        "table" => st.display = DisplayV2::Table,
        "tr" => st.display = DisplayV2::TableRow,
        "td" | "th" => {
            st.display = DisplayV2::TableCell;
            st.padding = [4, 8, 4, 8];
            if tag == "th" { st.font_bold = true; }
        }
        "h1" => { st.font_size = 26; st.line_height = 32; st.line_height_mult = None; st.font_bold = true; }
        "h2" => { st.font_size = 20; st.line_height = 26; st.line_height_mult = None; st.font_bold = true; }
        "h3" => { st.font_size = 17; st.line_height = 23; st.line_height_mult = None; st.font_bold = true; }
        "button" => {
            st.display = DisplayV2::InlineBlock;
            st.padding = [6, 12, 6, 12];
            st.background = ColorRgba { r: 226, g: 232, b: 240, a: 255 };
            st.border_radius = 6;
        }
        "input" | "textarea" | "select" => {
            st.display = DisplayV2::InlineBlock;
            st.padding = [6, 8, 6, 8];
            st.width = Some(220);
            st.height = Some(30);
            st.background = ColorRgba::WHITE;
            st.border_color = Some(ColorRgba { r: 148, g: 163, b: 184, a: 255 });
        }
        _ => {}
    }
    st
}
