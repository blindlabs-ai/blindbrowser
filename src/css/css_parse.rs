//! CSS stylesheet parser, specificity cascade, and default element styles.

use crate::constants::dom_css::NON_VISUAL_HTML_TAGS;
use crate::css_props::{apply_decl, strip_css_comments};
use crate::html_dom::ElementData;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ColorRgba {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}

impl ColorRgba {
    pub const TRANSPARENT: Self = Self { r: 0, g: 0, b: 0, a: 0 };
    pub const BLACK: Self = Self { r: 17, g: 24, b: 39, a: 255 };
    pub const WHITE: Self = Self { r: 255, g: 255, b: 255, a: 255 };
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Display {
    Block,
    Flex,
    None,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FlexDir {
    Row,
    Column,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Justify {
    Start,
    Center,
    End,
    SpaceBetween,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Align {
    Start,
    Center,
    End,
    Stretch,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Edges {
    pub top: u32,
    pub right: u32,
    pub bottom: u32,
    pub left: u32,
}

impl Edges {
    pub const ZERO: Self = Self { top: 0, right: 0, bottom: 0, left: 0 };
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ComputedStyle {
    pub display: Display,
    pub flex_direction: FlexDir,
    pub justify_content: Justify,
    pub align_items: Align,
    pub gap: u32,
    pub padding: Edges,
    pub margin: Edges,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub background: ColorRgba,
    pub color: ColorRgba,
    pub border_color: Option<ColorRgba>,
    pub border_radius: u32,
    pub font_size: u32,
    pub font_bold: bool,
}

impl Default for ComputedStyle {
    fn default() -> Self {
        Self {
            display: Display::Block,
            flex_direction: FlexDir::Row,
            justify_content: Justify::Start,
            align_items: Align::Stretch,
            gap: 0,
            padding: Edges::ZERO,
            margin: Edges::ZERO,
            width: None,
            height: None,
            background: ColorRgba::TRANSPARENT,
            color: ColorRgba::BLACK,
            border_color: None,
            border_radius: 0,
            font_size: 14,
            font_bold: false,
        }
    }
}

#[derive(Clone, Debug)]
pub struct CssRule {
    pub selector: String,
    pub specificity: u32,
    pub decls: Vec<(String, String)>,
}

pub fn parse_stylesheet(css: &str) -> Vec<CssRule> {
    let cleaned = strip_css_comments(css);
    let mut rules = Vec::new();
    for block in cleaned.split('}') {
        let Some((sel_part, decl_part)) = block.split_once('{') else {
            continue;
        };
        let decls = parse_declarations(decl_part);
        if decls.is_empty() {
            continue;
        }
        for sel in sel_part.split(',') {
            let trimmed = sel.trim();
            if !trimmed.is_empty() {
                rules.push(CssRule {
                    selector: trimmed.to_string(),
                    specificity: selector_specificity(trimmed),
                    decls: decls.clone(),
                });
            }
        }
    }
    rules
}

pub fn compute_style(el: &ElementData, parent: &ComputedStyle, rules: &[CssRule]) -> ComputedStyle {
    let mut st = default_tag_style(&el.tag, parent);
    let mut matched: Vec<(u32, usize, &CssRule)> = Vec::new();
    for (order, rule) in rules.iter().enumerate() {
        if selector_matches(el, &rule.selector) {
            matched.push((rule.specificity, order, rule));
        }
    }
    crate::util_sort::sort_stable_by_key(&mut matched, |(spec, order, _)| (*spec, *order));
    for (_, _, rule) in matched {
        for (k, v) in &rule.decls {
            apply_decl(&mut st, k, v);
        }
    }
    if !el.inline_style.is_empty() {
        for (k, v) in parse_declarations(&el.inline_style) {
            apply_decl(&mut st, &k, &v);
        }
    }
    if el.attrs.iter().any(|a| a.name == "hidden")
        || (el.tag == "template"
            && !el
                .attrs
                .iter()
                .any(|a| a.name == "shadowrootmode" || a.name == "shadowroot"))
    {
        st.display = Display::None;
    }
    st
}

fn default_tag_style(tag: &str, parent: &ComputedStyle) -> ComputedStyle {
    let mut st = ComputedStyle {
        color: parent.color,
        font_size: parent.font_size,
        font_bold: parent.font_bold,
        ..ComputedStyle::default()
    };
    if NON_VISUAL_HTML_TAGS.contains(&tag) {
        st.display = Display::None;
        return st;
    }
    match tag {
        "h1" => {
            st.font_size = 24;
            st.font_bold = true;
            st.margin = Edges { top: 6, right: 0, bottom: 8, left: 0 };
        }
        "h2" => {
            st.font_size = 20;
            st.font_bold = true;
            st.margin = Edges { top: 4, right: 0, bottom: 6, left: 0 };
        }
        "h3" => {
            st.font_size = 16;
            st.font_bold = true;
            st.margin = Edges { top: 4, right: 0, bottom: 4, left: 0 };
        }
        "button" => {
            st.padding = Edges { top: 6, right: 12, bottom: 6, left: 12 };
            st.background = ColorRgba { r: 226, g: 232, b: 240, a: 255 };
            st.border_color = Some(ColorRgba { r: 100, g: 116, b: 139, a: 255 });
            st.border_radius = 6;
        }
        "input" | "textarea" => {
            st.padding = Edges { top: 6, right: 8, bottom: 6, left: 8 };
            st.background = ColorRgba::WHITE;
            st.border_color = Some(ColorRgba { r: 148, g: 163, b: 184, a: 255 });
            st.border_radius = 4;
            st.width = Some(220);
            st.height = Some(30);
        }
        "a" => st.color = ColorRgba { r: 11, g: 87, b: 208, a: 255 },
        _ => {}
    }
    st
}

fn selector_specificity(sel: &str) -> u32 {
    if sel.starts_with('#') {
        100
    } else if sel.contains('#') {
        101
    } else if sel.starts_with('.') {
        10
    } else if sel.contains('.') {
        11
    } else if sel == "*" {
        0
    } else {
        1
    }
}

fn selector_matches(el: &ElementData, sel: &str) -> bool {
    if sel == "*" {
        return true;
    }
    if let Some(id) = sel.strip_prefix('#') {
        return el.id == id;
    }
    if let Some(cls) = sel.strip_prefix('.') {
        return el.classes.iter().any(|c| c == cls);
    }
    if let Some((tag, id)) = sel.split_once('#') {
        return el.tag == tag.to_ascii_lowercase() && el.id == id;
    }
    if let Some((tag, cls)) = sel.split_once('.') {
        return el.tag == tag.to_ascii_lowercase() && el.classes.iter().any(|c| c == cls);
    }
    el.tag == sel.to_ascii_lowercase()
}

fn parse_declarations(part: &str) -> Vec<(String, String)> {
    part.split(';')
        .filter_map(|item| {
            let (k, v) = item.split_once(':')?;
            let key = k.trim().to_ascii_lowercase();
            let val = v.trim().to_string();
            (!key.is_empty() && !val.is_empty()).then_some((key, val))
        })
        .collect()
}
