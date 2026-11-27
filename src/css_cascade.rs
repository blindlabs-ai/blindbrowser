//! CSS3 cascade engine: StyleV2 computation, specificity ordering, !important, and shorthands.

pub use crate::css_selectors::{selector_matches_v2, selector_specificity, MediaEnv, Specificity};
pub use crate::css_values::{
    eval_length_px, parse_stylesheet_v2, resolve_var_expr, CssDeclV2, CssRuleV2,
};

use crate::css_layout::ColorRgba;
use crate::css_props::parse_color;
use crate::css_values::{parse_decls_v2, parse_edges_v2, parse_grid_tracks};
use crate::html_dom::{Document, NodeId};
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DisplayV2 { Block, Inline, InlineBlock, Flex, Grid, Table, TableRow, TableCell, None }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PositionV2 { Static, Relative, Absolute, Fixed }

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
    pub position: PositionV2,
    pub top: Option<i32>,
    pub left: Option<i32>,
    pub z_index: i32,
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
    pub padding: [u32; 4],
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub background: ColorRgba,
    pub color: ColorRgba,
    pub border_color: Option<ColorRgba>,
    pub border_radius: u32,
    pub font_size: u32,
    pub line_height: u32,
    pub font_bold: bool,
    pub text_align: TextAlign,
    pub custom_vars: BTreeMap<String, String>,
}

impl Default for StyleV2 {
    fn default() -> Self {
        Self {
            display: DisplayV2::Block, position: PositionV2::Static, top: None, left: None,
            z_index: 0, flex_dir: FlexDirV2::Row, flex_wrap: false, flex_grow: 0,
            flex_shrink: 1, flex_basis: None, justify: JustifyV2::Start, align: AlignV2::Stretch,
            row_gap: 0, col_gap: 0, grid_cols: Vec::new(), grid_col_span: 1,
            margin: [0; 4], padding: [0; 4], width: None, height: None,
            background: ColorRgba::TRANSPARENT, color: ColorRgba::BLACK, border_color: None,
            border_radius: 0, font_size: 16, line_height: 22, font_bold: false,
            text_align: TextAlign::Left, custom_vars: BTreeMap::new(),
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
    let tag = doc.element(id).map(|e| e.tag.as_str()).unwrap_or("");
    let mut st = default_style_v2(tag, parent);
    let (mut norm, mut imp) = (Vec::new(), Vec::new());
    for (ord, r) in rules.iter().enumerate() {
        if selector_matches_v2(doc, id, &r.selector, env) {
            for d in &r.decls {
                if d.important { imp.push((r.specificity, ord, d)); }
                else { norm.push((r.specificity, ord, d)); }
            }
        }
    }
    norm.sort_by_key(|(s, o, _)| (*s, *o));
    imp.sort_by_key(|(s, o, _)| (*s, *o));
    let inline = doc.element(id).map(|e| parse_decls_v2(&e.inline_style)).unwrap_or_default();
    let mut ordered: Vec<CssDeclV2> = norm.into_iter().map(|(_, _, d)| d.clone()).collect();
    ordered.extend(inline.iter().filter(|d| !d.important).cloned());
    ordered.extend(imp.into_iter().map(|(_, _, d)| d.clone()));
    ordered.extend(inline.into_iter().filter(|d| d.important));
    for d in &ordered {
        if d.prop.starts_with("--") {
            st.custom_vars.insert(d.prop.clone(), d.val.clone());
        }
    }
    for d in &ordered {
        if !d.prop.starts_with("--") {
            let val = resolve_var_expr(&d.val, &st.custom_vars, 0);
            apply_decl_v2(&mut st, &d.prop, &val, pw, ph, env);
        }
    }
    st
}

fn default_style_v2(tag: &str, p: &StyleV2) -> StyleV2 {
    let mut st = StyleV2 {
        color: p.color, font_size: p.font_size, line_height: p.line_height,
        font_bold: p.font_bold, text_align: p.text_align, custom_vars: p.custom_vars.clone(),
        ..StyleV2::default()
    };
    match tag {
        "head" | "title" | "script" | "style" | "meta" | "link" => st.display = DisplayV2::None,
        "span" | "a" | "strong" | "em" | "b" | "i" | "code" => st.display = DisplayV2::Inline,
        "table" => st.display = DisplayV2::Table,
        "tr" => st.display = DisplayV2::TableRow,
        "td" | "th" => {
            st.display = DisplayV2::TableCell;
            st.padding = [4, 8, 4, 8];
            if tag == "th" { st.font_bold = true; }
        }
        "h1" => { st.font_size = 26; st.line_height = 32; st.font_bold = true; }
        "h2" => { st.font_size = 20; st.line_height = 26; st.font_bold = true; }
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

fn apply_decl_v2(st: &mut StyleV2, k: &str, raw: &str, pw: u32, ph: u32, env: &MediaEnv) {
    let low = raw.trim().to_ascii_lowercase();
    let px_w = |v: &str| eval_length_px(v, pw, st.font_size, env).map(|n| n.max(0) as u32);
    let px_h = |v: &str| eval_length_px(v, ph, st.font_size, env).map(|n| n.max(0) as u32);
    match k {
        "display" => st.display = match low.as_str() {
            "none" => DisplayV2::None, "inline" => DisplayV2::Inline,
            "inline-block" => DisplayV2::InlineBlock, "flex" => DisplayV2::Flex,
            "grid" => DisplayV2::Grid, "table" => DisplayV2::Table,
            "table-row" => DisplayV2::TableRow, "table-cell" => DisplayV2::TableCell,
            _ => DisplayV2::Block,
        },
        "position" => st.position = match low.as_str() {
            "relative" => PositionV2::Relative, "absolute" => PositionV2::Absolute,
            "fixed" => PositionV2::Fixed, _ => PositionV2::Static,
        },
        "top" => st.top = eval_length_px(&low, ph, st.font_size, env),
        "left" => st.left = eval_length_px(&low, pw, st.font_size, env),
        "z-index" => if let Ok(z) = low.parse::<i32>() { st.z_index = z; },
        "flex-direction" => st.flex_dir = if low == "column" { FlexDirV2::Column } else { FlexDirV2::Row },
        "flex-wrap" => st.flex_wrap = low.starts_with("wrap"),
        "flex-grow" => if let Ok(g) = low.parse::<u32>() { st.flex_grow = g; },
        "flex-shrink" => if let Ok(s) = low.parse::<u32>() { st.flex_shrink = s; },
        "flex-basis" => st.flex_basis = px_w(&low),
        "flex" => {
            let p: Vec<&str> = low.split_whitespace().collect();
            if let Some(g) = p.first().and_then(|s| s.parse::<u32>().ok()) { st.flex_grow = g; }
            if let Some(s) = p.get(1).and_then(|s| s.parse::<u32>().ok()) { st.flex_shrink = s; }
            if let Some(b) = p.get(2).and_then(|s| px_w(s)) { st.flex_basis = Some(b); }
        }
        "justify-content" => st.justify = match low.as_str() {
            "center" => JustifyV2::Center, "flex-end" | "end" => JustifyV2::End,
            "space-between" => JustifyV2::SpaceBetween, "space-around" => JustifyV2::SpaceAround,
            _ => JustifyV2::Start,
        },
        "align-items" => st.align = match low.as_str() {
            "flex-start" | "start" => AlignV2::Start, "center" => AlignV2::Center,
            "flex-end" | "end" => AlignV2::End, _ => AlignV2::Stretch,
        },
        "gap" => if let Some(g) = px_w(&low) { st.row_gap = g; st.col_gap = g; },
        "row-gap" => if let Some(g) = px_h(&low) { st.row_gap = g; },
        "column-gap" => if let Some(g) = px_w(&low) { st.col_gap = g; },
        "grid-template-columns" => st.grid_cols = parse_grid_tracks(&low, pw, st.font_size, env),
        "grid-column" => if let Some(n) = low.strip_prefix("span").and_then(|s| s.trim().parse::<u32>().ok()) {
            st.grid_col_span = n.max(1);
        },
        "margin" => st.margin = parse_edges_v2(&low, pw, st.font_size, env),
        "padding" => st.padding = parse_edges_v2(&low, pw, st.font_size, env),
        "width" => st.width = px_w(&low),
        "height" => st.height = px_h(&low),
        "background" | "background-color" => if let Some(c) = parse_color(&low) { st.background = c; },
        "color" => if let Some(c) = parse_color(&low) { st.color = c; },
        "border-color" => st.border_color = parse_color(&low),
        "border" => for tok in low.split_whitespace() {
            if let Some(c) = parse_color(tok) { st.border_color = Some(c); }
        },
        "border-radius" => if let Some(r) = px_w(&low) { st.border_radius = r; },
        "font-size" => if let Some(fs) = px_w(&low) {
            st.font_size = fs.max(8);
            st.line_height = st.font_size.saturating_add(6);
        },
        "line-height" => if let Some(lh) = px_w(&low) { st.line_height = lh.max(st.font_size); },
        "font-weight" => st.font_bold = low == "bold" || low.parse::<u32>().is_ok_and(|n| n >= 600),
        "text-align" => st.text_align = match low.as_str() {
            "center" => TextAlign::Center, "right" => TextAlign::Right, _ => TextAlign::Left,
        },
        _ => {}
    }
}
