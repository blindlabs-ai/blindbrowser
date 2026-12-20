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
use crate::css_props::parse_color;
use crate::css_selectors::{selector_matches_compiled, BucketKey, CompiledSelector};
use crate::css_values::{parse_decls_v2, resolve_var_expr_opt};
use crate::html_dom::{Document, ElementData, NodeId};
use std::borrow::Cow;
use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, OnceLock};

fn empty_custom_vars() -> Arc<BTreeMap<String, String>> {
    static EMPTY: OnceLock<Arc<BTreeMap<String, String>>> = OnceLock::new();
    Arc::clone(EMPTY.get_or_init(|| Arc::new(BTreeMap::new())))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DisplayV2 {
    Block,
    Inline,
    InlineBlock,
    Flex,
    Grid,
    Table,
    InlineTable,
    TableRowGroup,
    TableHeaderGroup,
    TableFooterGroup,
    TableRow,
    TableCell,
    TableCaption,
    TableColumnGroup,
    TableColumn,
    Contents,
    None,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PositionV2 { Static, Relative, Absolute, Fixed, Sticky }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BgSizeV2 { Auto, Cover, Contain }

pub(crate) const DATA_SVG_PREFIX: &str = "data:image/svg+xml";
pub(crate) const BORDER_ALL_EXPLICIT: u8 = 0x0F;
pub(crate) const SVG_EXP_FILL: u8 = 0x01;
pub(crate) const SVG_EXP_STROKE: u8 = 0x02;
pub(crate) const SVG_EXP_STROKE_W: u8 = 0x04;
pub(crate) const SVG_EXP_FILL_OP: u8 = 0x08;
pub(crate) const SVG_EXP_STROKE_OP: u8 = 0x10;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SvgCssPaint {
    #[default]
    Unset,
    None,
    CurrentColor,
    Color(ColorRgba),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BgImageV2 {
    None,
    SvgData(Arc<str>),
    GradientColor(ColorRgba),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextAlign { Left, Center, Right }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FlexDirV2 { Row, RowReverse, Column, ColumnReverse }

impl FlexDirV2 {
    #[inline]
    pub fn is_row(self) -> bool {
        matches!(self, Self::Row | Self::RowReverse)
    }

    #[inline]
    pub fn is_reverse(self) -> bool {
        matches!(self, Self::RowReverse | Self::ColumnReverse)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum JustifyV2 { Start, Center, End, SpaceBetween, SpaceAround, SpaceEvenly }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AlignV2 { Start, Center, End, Stretch, Baseline }

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BoxSizingV2 {
    #[default]
    ContentBox,
    BorderBox,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FloatV2 {
    #[default]
    None,
    Left,
    Right,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ClearV2 {
    #[default]
    None,
    Left,
    Right,
    Both,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GridTrack {
    Px(u32),
    Pct(u32),
    Fr(u32),
    Auto,
    MinContent,
    MaxContent,
    MinMaxPx(u32, u32),
    MinMaxFr(u32, u32),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GridTrackSpec {
    Track(GridTrack),
    AutoRepeat { is_fit: bool, pattern: Vec<GridTrack> },
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum GridLine {
    #[default]
    Auto,
    Line(i32),
    Span(u32),
    Named(String),
    NamedNth(String, i32),
    SpanNamed(u32, String),
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GridAxisPlace {
    pub start: GridLine,
    pub end: GridLine,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GridAreaDef {
    pub name: String,
    pub row_start: usize,
    pub row_end: usize,
    pub col_start: usize,
    pub col_end: usize,
}

#[derive(Clone, Debug, PartialEq)]
pub struct StyleV2 {
    pub display: DisplayV2,
    pub inline_flex: bool,
    pub position: PositionV2,
    pub top: Option<i32>,
    pub left: Option<i32>,
    pub right: Option<i32>,
    pub bottom: Option<i32>,
    pub inset_pct: [Option<f32>; 4],
    pub z_index: i32,
    pub z_index_auto: bool,
    pub flex_dir: FlexDirV2,
    pub flex_wrap: bool,
    pub flex_wrap_reverse: bool,
    pub flex_grow: u32,
    pub flex_grow_f32: f32,
    pub flex_shrink: f32,
    pub flex_basis: Option<u32>,
    pub flex_basis_pct: Option<f32>,
    pub flex_basis_calc: Option<(f32, f32)>,
    pub order: i32,
    pub justify: JustifyV2,
    pub align: AlignV2,
    pub align_self: Option<AlignV2>,
    pub row_gap: u32,
    pub col_gap: u32,
    pub grid_cols: Vec<GridTrack>,
    pub grid_rows: Vec<GridTrack>,
    pub grid_cols_spec: Vec<GridTrackSpec>,
    pub grid_rows_spec: Vec<GridTrackSpec>,
    pub grid_col_line_names: Vec<(u16, String)>,
    pub grid_row_line_names: Vec<(u16, String)>,
    pub grid_auto_rows: Vec<GridTrack>,
    pub grid_auto_cols: Vec<GridTrack>,
    pub grid_auto_flow_col: bool,
    pub grid_auto_flow_dense: bool,
    pub grid_auto_fit: bool,
    pub grid_areas: Option<Arc<[GridAreaDef]>>,
    pub grid_area: Option<Arc<str>>,
    pub grid_col: GridAxisPlace,
    pub grid_row: GridAxisPlace,
    pub grid_col_span: u32,
    pub margin: [i32; 4],
    pub margin_auto_x: bool,
    pub margin_left_auto: bool,
    pub margin_right_auto: bool,
    pub margin_top_auto: bool,
    pub margin_bottom_auto: bool,
    pub padding: [u32; 4],
    pub padding_pct: [Option<f32>; 4],
    pub margin_pct: [Option<f32>; 4],
    pub width: Option<u32>,
    pub width_pct: Option<f32>,
    pub width_calc: Option<(f32, f32)>,
    pub fit_content: bool,
    pub height: Option<u32>,
    pub height_pct: Option<f32>,
    pub height_calc: Option<(f32, f32)>,
    pub max_width: Option<u32>,
    pub max_width_pct: Option<f32>,
    pub min_width: Option<u32>,
    pub min_width_pct: Option<f32>,
    pub min_height: Option<u32>,
    pub min_height_pct: Option<f32>,
    pub max_height: Option<u32>,
    pub max_height_pct: Option<f32>,
    pub aspect_ratio: Option<(u32, u32)>,
    pub overflow_hidden: bool,
    pub text_ellipsis: bool,
    pub transform_tx: i32,
    pub transform_ty: i32,
    pub transform_tx_pct: i32,
    pub transform_ty_pct: i32,
    pub has_transform: bool,
    pub background: ColorRgba,
    pub bg_image: BgImageV2,
    pub bg_size: BgSizeV2,
    pub bg_pos: Option<(u8, u8)>,
    pub bg_clip_text: bool,
    pub color: ColorRgba,
    pub border_color: Option<ColorRgba>,
    pub border_width: u32,
    pub border_widths: [u32; 4],
    pub border_widths_explicit: u8,
    pub border_radius: u32,
    pub svg_fill: SvgCssPaint,
    pub svg_stroke: SvgCssPaint,
    pub svg_stroke_width: f32,
    pub svg_fill_opacity: f32,
    pub svg_stroke_opacity: f32,
    pub svg_explicit: u8,
    pub font_size: u32,
    pub line_height: u32,
    pub line_height_mult: Option<u16>,
    pub font_bold: bool,
    pub font_mono: bool,
    pub has_important_color: bool,
    pub has_important_bg: bool,
    pub text_align: TextAlign,
    pub preserve_newlines: bool,
    pub nowrap: bool,
    pub opacity: f32,
    pub visibility_hidden: bool,
    pub sr_clip_hidden: bool,
    pub box_sizing: BoxSizingV2,
    pub float_mode: FloatV2,
    pub clear_mode: ClearV2,
    pub clear_before: ClearV2,
    pub clear_after: ClearV2,
    pub color_scheme: Option<bool>,
    pub anim_name: Option<String>, pub anim_fill_forwards: bool, pub anim_reverse: bool, pub anim_infinite: bool,
    pub custom_vars: Arc<BTreeMap<String, String>>,
}

impl Default for StyleV2 {
    fn default() -> Self {
        Self {
            display: DisplayV2::Block, inline_flex: false, position: PositionV2::Static,
            top: None, left: None, right: None, bottom: None, inset_pct: [None; 4],
            z_index: 0, z_index_auto: true,
            flex_dir: FlexDirV2::Row, flex_wrap: false, flex_wrap_reverse: false,
            flex_grow: 0, flex_grow_f32: 0.0, flex_shrink: 1.0,
            flex_basis: None, flex_basis_pct: None, flex_basis_calc: None, order: 0,
            justify: JustifyV2::Start,
            align: AlignV2::Stretch, align_self: None, row_gap: 0, col_gap: 0,
            grid_cols: Vec::new(), grid_rows: Vec::new(),
            grid_cols_spec: Vec::new(), grid_rows_spec: Vec::new(),
            grid_col_line_names: Vec::new(), grid_row_line_names: Vec::new(),
            grid_auto_rows: Vec::new(), grid_auto_cols: Vec::new(),
            grid_auto_flow_col: false,
            grid_auto_flow_dense: false, grid_auto_fit: false, grid_areas: None,
            grid_area: None, grid_col: GridAxisPlace::default(),
            grid_row: GridAxisPlace::default(),
            grid_col_span: 1, margin: [0; 4], margin_auto_x: false, margin_left_auto: false,
            margin_right_auto: false, margin_top_auto: false, margin_bottom_auto: false,
            padding: [0; 4], padding_pct: [None; 4], margin_pct: [None; 4],
            width: None, width_pct: None, width_calc: None,
            fit_content: false, height: None, height_pct: None, height_calc: None,
            max_width: None, max_width_pct: None,
            min_width: None, min_width_pct: None, min_height: None, min_height_pct: None,
            max_height: None, max_height_pct: None,
            aspect_ratio: None,
            overflow_hidden: false, text_ellipsis: false, transform_tx: 0, transform_ty: 0,
            transform_tx_pct: 0, transform_ty_pct: 0, has_transform: false,
            background: ColorRgba::TRANSPARENT,
            bg_image: BgImageV2::None,
            bg_size: BgSizeV2::Auto,
            bg_pos: None,
            bg_clip_text: false,
            color: ColorRgba::BLACK,
            border_color: None,
            border_width: 0,
            border_widths: [0; 4],
            border_widths_explicit: 0,
            border_radius: 0,
            svg_fill: SvgCssPaint::Unset,
            svg_stroke: SvgCssPaint::Unset,
            svg_stroke_width: 1.0,
            svg_fill_opacity: 1.0,
            svg_stroke_opacity: 1.0,
            svg_explicit: 0,
            font_size: 16,
            line_height: 22,
            line_height_mult: None, font_bold: false, font_mono: false,
            has_important_color: false, has_important_bg: false,
            text_align: TextAlign::Left, preserve_newlines: false, nowrap: false,
            opacity: 1.0, visibility_hidden: false, sr_clip_hidden: false,
            box_sizing: BoxSizingV2::ContentBox,
            float_mode: FloatV2::None,
            clear_mode: ClearV2::None,
            clear_before: ClearV2::None,
            clear_after: ClearV2::None,
            color_scheme: None,
            anim_name: None, anim_fill_forwards: false, anim_reverse: false, anim_infinite: false,
            custom_vars: empty_custom_vars(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PseudoClearKind {
    Before,
    After,
}

#[derive(Clone, Debug)]
struct PseudoClearRule {
    sel: CompiledSelector,
    kind: PseudoClearKind,
    clear: ClearV2,
}

fn strip_ascii_suffix_ci<'a>(s: &'a str, suf: &str) -> Option<&'a str> {
    let sb = s.as_bytes();
    let fb = suf.as_bytes();
    if sb.len() < fb.len() {
        return None;
    }
    let split = sb.len() - fb.len();
    if sb[split..].eq_ignore_ascii_case(fb) && s.is_char_boundary(split) {
        Some(&s[..split])
    } else {
        None
    }
}

fn parse_pseudo_clear_rule(r: &CssRuleV2) -> Option<(&str, PseudoClearKind, ClearV2)> {
    let trim_sel = r.selector.trim();
    let (base, kind) = if let Some(b) = strip_ascii_suffix_ci(trim_sel, "::before") {
        (b, PseudoClearKind::Before)
    } else if let Some(b) = strip_ascii_suffix_ci(trim_sel, ":before") {
        (b, PseudoClearKind::Before)
    } else if let Some(b) = strip_ascii_suffix_ci(trim_sel, "::after") {
        (b, PseudoClearKind::After)
    } else if let Some(b) = strip_ascii_suffix_ci(trim_sel, ":after") {
        (b, PseudoClearKind::After)
    } else {
        return None;
    };
    let mut clear_val = ClearV2::None;
    let mut disp_ok = true;
    for d in &r.decls {
        if d.prop == "clear" {
            clear_val = match d.val.trim().to_ascii_lowercase().as_str() {
                "left" | "inline-start" => ClearV2::Left,
                "right" | "inline-end" => ClearV2::Right,
                "both" => ClearV2::Both,
                "none" => ClearV2::None,
                _ => clear_val,
            };
        } else if d.prop == "display" {
            let dv = d.val.trim().to_ascii_lowercase();
            disp_ok = !matches!(dv.as_str(), "none" | "inline" | "contents");
        }
    }
    if clear_val == ClearV2::None || !disp_ok {
        return None;
    }
    let eff_base = if base.trim().is_empty() { "*" } else { base.trim() };
    Some((eff_base, kind, clear_val))
}

#[derive(Clone, Debug, Default)]
pub struct RuleIndex {
    compiled: Vec<CompiledSelector>,
    by_id: HashMap<String, Vec<usize>>,
    by_class: HashMap<String, Vec<usize>>,
    by_tag: HashMap<String, Vec<usize>>,
    universal: Vec<usize>,
    pseudo_clears: Vec<PseudoClearRule>,
}

impl RuleIndex {
    pub fn build(rules: &[CssRuleV2]) -> Self {
        let mut idx = Self {
            compiled: Vec::with_capacity(rules.len()),
            by_id: HashMap::new(),
            by_class: HashMap::new(),
            by_tag: HashMap::new(),
            universal: Vec::new(),
            pseudo_clears: Vec::new(),
        };
        for (ord, r) in rules.iter().enumerate() {
            let cs = CompiledSelector::parse(&r.selector);
            for bucket in cs.rightmost_buckets() {
                match bucket {
                    BucketKey::Id(id) => idx.by_id.entry(id.to_owned()).or_default().push(ord),
                    BucketKey::Class(cls) => {
                        idx.by_class.entry(cls.to_owned()).or_default().push(ord);
                    }
                    BucketKey::Tag(tag) => idx.by_tag.entry(tag.to_owned()).or_default().push(ord),
                    BucketKey::Universal => idx.universal.push(ord),
                }
            }
            if let Some((base, kind, clear)) = parse_pseudo_clear_rule(r) {
                idx.pseudo_clears.push(PseudoClearRule {
                    sel: CompiledSelector::parse(base),
                    kind,
                    clear,
                });
            }
            idx.compiled.push(cs);
        }
        idx
    }

    pub fn len(&self) -> usize {
        self.compiled.len()
    }

    pub fn is_empty(&self) -> bool {
        self.compiled.is_empty()
    }

    pub fn collect_candidates(&self, el: &ElementData, out: &mut Vec<usize>) {
        out.clear();
        if !el.id.is_empty() {
            if let Some(v) = self.by_id.get(&el.id) {
                out.extend_from_slice(v);
            }
        }
        for cls in &el.classes {
            if let Some(v) = self.by_class.get(cls) {
                out.extend_from_slice(v);
            }
        }
        if !el.tag.is_empty() {
            if el.tag.bytes().any(|b| b.is_ascii_uppercase()) {
                let low = el.tag.to_ascii_lowercase();
                if let Some(v) = self.by_tag.get(&low) {
                    out.extend_from_slice(v);
                }
            } else if let Some(v) = self.by_tag.get(&el.tag) {
                out.extend_from_slice(v);
            }
        }
        out.extend_from_slice(&self.universal);
        crate::util_sort::sort_stable(out);
        out.dedup();
    }

    pub(crate) fn matches(
        &self,
        doc: &Document,
        id: NodeId,
        ord: usize,
        env: &MediaEnv,
        scope_root: Option<NodeId>,
    ) -> bool {
        self.compiled
            .get(ord)
            .is_some_and(|cs| selector_matches_compiled(doc, id, cs, env, scope_root))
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

pub fn compute_style_v2_with_index(
    doc: &Document,
    id: NodeId,
    parent: &StyleV2,
    rules: &[CssRuleV2],
    index: Option<&RuleIndex>,
    parent_sz: (u32, u32),
    env: &MediaEnv,
    scope_root: Option<NodeId>,
    cand_scratch: &mut Vec<usize>,
) -> StyleV2 {
    compute_style_v2_full_indexed(
        doc,
        id,
        parent,
        rules,
        &[],
        None,
        (parent_sz.0, Some(parent_sz.1)),
        Some(parent_sz.1),
        env,
        scope_root,
        index,
        cand_scratch,
    )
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
    let mut cand_scratch = Vec::new();
    compute_style_v2_full_indexed(
        doc,
        id,
        parent,
        rules,
        host_rules,
        slotted,
        (parent_sz.0, Some(parent_sz.1)),
        Some(parent_sz.1),
        env,
        scope_root,
        None,
        &mut cand_scratch,
    )
}

fn push_rule_decls<'a>(
    norm_orig: u8,
    imp_orig: u8,
    ord: usize,
    r: &'a CssRuleV2,
    norm: &mut Vec<(u8, u32, Specificity, usize, &'a CssDeclV2)>,
    imp: &mut Vec<(u8, u32, Specificity, usize, &'a CssDeclV2)>,
) {
    for d in &r.decls {
        if d.important {
            imp.push((imp_orig, u32::MAX - r.layer, r.specificity, ord, d));
        } else {
            norm.push((norm_orig, r.layer, r.specificity, ord, d));
        }
    }
}

pub(crate) fn compute_style_v2_full_indexed(
    doc: &Document,
    id: NodeId,
    parent: &StyleV2,
    rules: &[CssRuleV2],
    host_rules: &[CssRuleV2],
    slotted: Option<(&[CssRuleV2], NodeId)>,
    parent_sz: (u32, Option<u32>),
    pos_cb_h: Option<u32>,
    env: &MediaEnv,
    scope_root: Option<NodeId>,
    index: Option<&RuleIndex>,
    cand_scratch: &mut Vec<usize>,
) -> StyleV2 {
    let (pw, ph_opt) = parent_sz;
    let tag = doc.element(id).map(|e| e.tag.as_str()).unwrap_or("");
    let mut st = default_style_v2(doc, id, tag, parent);
    let ua_display = st.display;
    apply_html_presentational_attrs(doc, id, tag, pw, ph_opt, &mut st);
    let (mut norm, mut imp) = (Vec::new(), Vec::new());
    for (ord, r) in host_rules.iter().enumerate() {
        if selector_matches_in_scope(doc, id, &r.selector, env, Some(id)) {
            push_rule_decls(0, 1, ord, r, &mut norm, &mut imp);
        }
    }
    if let Some((slotted_rules, sr_id)) = slotted {
        for (ord, r) in slotted_rules.iter().enumerate() {
            if selector_matches_in_scope(doc, id, &r.selector, env, Some(sr_id)) {
                push_rule_decls(0, 1, ord, r, &mut norm, &mut imp);
            }
        }
    }
    if let Some(idx) = index.filter(|ix| ix.len() == rules.len()) {
        if let Some(el) = doc.element(id) {
            idx.collect_candidates(el, cand_scratch);
            for &ord in cand_scratch.iter() {
                if let Some(r) = rules.get(ord) {
                    if idx.matches(doc, id, ord, env, scope_root) {
                        push_rule_decls(1, 0, ord, r, &mut norm, &mut imp);
                    }
                }
            }
        }
    } else {
        for (ord, r) in rules.iter().enumerate() {
            if selector_matches_in_scope(doc, id, &r.selector, env, scope_root) {
                push_rule_decls(1, 0, ord, r, &mut norm, &mut imp);
            }
        }
    }
    crate::util_sort::sort_stable_by_key(&mut norm, |(orig, lay, s, o, _)| (*orig, *lay, *s, *o));
    crate::util_sort::sort_stable_by_key(&mut imp, |(orig, lay, s, o, _)| (*orig, *lay, *s, *o));
    let inline = doc
        .element(id)
        .filter(|e| !e.inline_style.is_empty())
        .map(|e| parse_decls_v2(&e.inline_style))
        .unwrap_or_default();
    let mut ordered: Vec<&CssDeclV2> = norm.into_iter().map(|(_, _, _, _, d)| d).collect();
    ordered.extend(inline.iter().filter(|d| !d.important));
    ordered.extend(imp.into_iter().map(|(_, _, _, _, d)| d));
    ordered.extend(inline.iter().filter(|d| d.important));
    if ordered.iter().any(|d| d.prop.starts_with("--")) {
        let vars_mut = Arc::make_mut(&mut st.custom_vars);
        for d in &ordered {
            if !d.prop.starts_with("--") {
                continue;
            }
            if d.val.eq_ignore_ascii_case("initial") {
                vars_mut.remove(&d.prop);
            } else if d.val.eq_ignore_ascii_case("inherit")
                || d.val.eq_ignore_ascii_case("unset")
            {
                match parent.custom_vars.get(&d.prop) {
                    Some(pv) => {
                        vars_mut.insert(d.prop.clone(), pv.clone());
                    }
                    None => {
                        vars_mut.remove(&d.prop);
                    }
                }
            } else {
                vars_mut.insert(d.prop.clone(), d.val.clone());
            }
        }
        if ordered.iter().any(|d| d.prop.starts_with("--") && d.val.contains("var(")) {
            let mut var_snap = vars_mut.clone();
            for d in &ordered {
                if d.prop.starts_with("--")
                    && d.val.contains("var(")
                    && vars_mut.get(&d.prop).is_some_and(|cur| cur == &d.val)
                {
                    let saved = match parent.custom_vars.get(&d.prop) {
                        Some(pv) => var_snap.insert(d.prop.clone(), pv.clone()),
                        None => var_snap.remove(&d.prop),
                    };
                    let resolved_opt = resolve_var_expr_opt(&d.val, &var_snap, 0);
                    if let Some(old) = saved {
                        var_snap.insert(d.prop.clone(), old);
                    } else {
                        var_snap.remove(&d.prop);
                    }
                    match resolved_opt {
                        Some(resolved) => {
                            vars_mut.insert(d.prop.clone(), resolved);
                        }
                        None => {
                            vars_mut.remove(&d.prop);
                        }
                    }
                }
            }
        }
    }
    fn rv<'a>(s: &'a str, m: &BTreeMap<String, String>) -> Cow<'a, str> {
        if s.contains("var(") { Cow::Owned(resolve_var_expr(s, m, 0)) } else { Cow::Borrowed(s) }
    }
    for d in &ordered {
        if matches!(d.prop.as_str(), "font-size" | "position" | "color-scheme") {
            let val = rv(&d.val, &st.custom_vars);
            apply_decl_v2(&mut st, tag, ua_display, &d.prop, &val, pw, ph_opt, parent, env);
        }
    }
    let mut eff_env_buf = None;
    if tag == "html" && st.font_size != env.root_font_px {
        let mut cloned = env.clone();
        cloned.root_font_px = st.font_size;
        eff_env_buf = Some(cloned);
    }
    let eff_env = eff_env_buf.as_ref().unwrap_or(env);
    let eff_pw = match st.position {
        PositionV2::Fixed => eff_env.viewport_w,
        _ => pw,
    };
    let eff_ph = match st.position {
        PositionV2::Fixed => Some(eff_env.viewport_h),
        PositionV2::Absolute => pos_cb_h,
        _ if tag == "html" => Some(eff_env.viewport_h),
        _ => ph_opt,
    };
    for d in &ordered {
        if matches!(d.prop.as_str(), "color" | "-webkit-text-fill-color") {
            if d.important {
                st.has_important_color = true;
            }
            let val = rv(&d.val, &st.custom_vars);
            apply_decl_v2(&mut st, tag, ua_display, &d.prop, &val, eff_pw, eff_ph, parent, eff_env);
            if val.trim().eq_ignore_ascii_case("inherit") {
                match d.prop.as_str() {
                    "grid-auto-rows" => st.grid_auto_rows.clone_from(&parent.grid_auto_rows),
                    "grid-auto-columns" => st.grid_auto_cols.clone_from(&parent.grid_auto_cols),
                    _ => {}
                }
            }
        }
    }
    for d in &ordered {
        if !d.prop.starts_with("--")
            && !matches!(
                d.prop.as_str(),
                "font-size" | "position" | "color-scheme" | "color" | "-webkit-text-fill-color"
            )
        {
            if d.important && matches!(d.prop.as_str(), "background" | "background-color") {
                st.has_important_bg = true;
            }
            let val = rv(&d.val, &st.custom_vars);
            apply_decl_v2(&mut st, tag, ua_display, &d.prop, &val, eff_pw, eff_ph, parent, eff_env);
            if val.trim().eq_ignore_ascii_case("inherit") {
                match d.prop.as_str() {
                    "grid-auto-rows" => st.grid_auto_rows.clone_from(&parent.grid_auto_rows),
                    "grid-auto-columns" => st.grid_auto_cols.clone_from(&parent.grid_auto_cols),
                    _ => {}
                }
            }
        }
    }
    if st.anim_fill_forwards && !st.anim_infinite {
        if let Some(n) = st.anim_name.as_deref() {
            let k = format!("{}{n}!", if st.anim_reverse { "@kf/f/" } else { "@kf/t/" });
            if let Some(r) = rules.iter().rev().find(|r| r.selector == k) {
                for d in &r.decls {
                    let v = rv(&d.val, &st.custom_vars);
                    apply_decl_v2(&mut st, tag, ua_display, &d.prop, &v, eff_pw, eff_ph, parent, eff_env);
                }
            }
        }
    }
    if let Some(idx) = index.filter(|ix| ix.len() == rules.len()) {
        for pr in &idx.pseudo_clears {
            if selector_matches_compiled(doc, id, &pr.sel, env, scope_root) {
                match pr.kind {
                    PseudoClearKind::Before => st.clear_before = pr.clear,
                    PseudoClearKind::After => st.clear_after = pr.clear,
                }
            }
        }
    } else {
        for r in rules {
            if let Some((base, kind, clear)) = parse_pseudo_clear_rule(r) {
                if selector_matches_in_scope(doc, id, base, env, scope_root) {
                    match kind {
                        PseudoClearKind::Before => st.clear_before = clear,
                        PseudoClearKind::After => st.clear_after = clear,
                    }
                }
            }
        }
    }
    if st.float_mode != FloatV2::None {
        if st.display == DisplayV2::Inline {
            st.display = DisplayV2::Block;
        } else if st.display == DisplayV2::InlineTable {
            st.display = DisplayV2::Table;
        }
    }
    let sr_tiny = st.width.is_some_and(|w| w <= 1)
        && st.height.is_some_and(|h| h <= 1)
        && st.overflow_hidden;
    if doc.is_in_inert_template(id)
        || st.sr_clip_hidden
        || sr_tiny
        || (st.width == Some(1) && st.height == Some(1))
    {
        st.display = DisplayV2::None;
    }
    st
}

pub(crate) fn is_closed_details_child(doc: &Document, id: NodeId, tag: &str) -> bool {
    doc.node(id).and_then(|n| n.parent).is_some_and(|pid| {
        doc.element(pid).is_some_and(|pe| pe.tag == "details")
            && doc.get_attr(pid, "open").is_none()
            && tag != "summary"
    })
}

fn default_style_v2(doc: &Document, id: NodeId, tag: &str, p: &StyleV2) -> StyleV2 {
    let mut st = StyleV2 {
        color: p.color, font_size: p.font_size, line_height: p.line_height,
        line_height_mult: p.line_height_mult, font_bold: p.font_bold, font_mono: p.font_mono,
        text_align: p.text_align, preserve_newlines: p.preserve_newlines, nowrap: p.nowrap,
        visibility_hidden: p.visibility_hidden,
        color_scheme: p.color_scheme,
        svg_fill: p.svg_fill,
        svg_stroke: p.svg_stroke,
        svg_stroke_width: p.svg_stroke_width,
        svg_fill_opacity: p.svg_fill_opacity,
        svg_stroke_opacity: p.svg_stroke_opacity,
        custom_vars: Arc::clone(&p.custom_vars),
        ..StyleV2::default()
    };
    if matches!(tag, "pre" | "code" | "kbd" | "samp") {
        st.font_mono = true;
    }
    let ua_hidden = doc
        .get_attr(id, "hidden")
        .is_some_and(|v| !v.eq_ignore_ascii_case("until-found"))
        || doc.is_in_inert_template(id)
        || (tag == "dialog" && doc.get_attr(id, "open").is_none())
        || (doc.get_attr(id, "popover").is_some() && doc.get_attr(id, "popover-open").is_none())
        || is_closed_details_child(doc, id, tag);
    if NON_VISUAL_HTML_TAGS.contains(&tag) || matches!(tag, "datalist" | "source" | "track" | "param") {
        st.display = DisplayV2::None;
        return st;
    }
    let is_inline_tag = INLINE_HTML_TAGS.contains(&tag)
        || matches!(
            tag,
            "var"
                | "samp"
                | "cite"
                | "dfn"
                | "mark"
                | "q"
                | "s"
                | "sub"
                | "sup"
                | "u"
                | "tt"
                | "data"
                | "bdi"
                | "bdo"
                | "del"
                | "ins"
                | "img"
                | "br"
                | "wbr"
        );
    if is_inline_tag {
        st.display = if ua_hidden { DisplayV2::None } else { DisplayV2::Inline };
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
        "slot" => st.display = DisplayV2::Contents,
        "center" => st.text_align = TextAlign::Center,
        "svg" => {
            st.display = DisplayV2::InlineBlock;
        }
        "pre" => {
            st.display = DisplayV2::Block;
            st.preserve_newlines = true;
        }
        "table" => {
            st.display = DisplayV2::Table;
            st.box_sizing = BoxSizingV2::BorderBox;
        }
        "thead" => st.display = DisplayV2::TableHeaderGroup,
        "tbody" => st.display = DisplayV2::TableRowGroup,
        "tfoot" => st.display = DisplayV2::TableFooterGroup,
        "tr" => st.display = DisplayV2::TableRow,
        "td" | "th" => {
            st.display = DisplayV2::TableCell;
            st.padding = [4, 8, 4, 8];
            if tag == "th" { st.font_bold = true; }
        }
        "caption" => st.display = DisplayV2::TableCaption,
        "colgroup" => st.display = DisplayV2::TableColumnGroup,
        "col" => st.display = DisplayV2::TableColumn,
        "h1" => {
            let fs = p.font_size.saturating_mul(2).max(1);
            st.font_size = fs;
            st.line_height = ((fs as f32 * 1.32).round() as u32).max(fs.saturating_add(4));
            st.line_height_mult = None;
            st.font_bold = true;
        }
        "h2" => {
            let fs = ((p.font_size as f32 * 1.5).round() as u32).max(1);
            st.font_size = fs;
            st.line_height = ((fs as f32 * 1.32).round() as u32).max(fs.saturating_add(4));
            st.line_height_mult = None;
            st.font_bold = true;
        }
        "h3" => {
            let fs = ((p.font_size as f32 * 1.17).round() as u32).max(1);
            st.font_size = fs;
            st.line_height = ((fs as f32 * 1.32).round() as u32).max(fs.saturating_add(4));
            st.line_height_mult = None;
            st.font_bold = true;
        }
        "button" => {
            st.display = DisplayV2::InlineBlock;
            st.padding = [6, 12, 6, 12];
            st.background = ColorRgba { r: 226, g: 232, b: 240, a: 255 };
            st.border_radius = 6;
        }
        "input" | "textarea" | "select" => {
            if tag == "input"
                && doc
                    .get_attr(id, "type")
                    .is_some_and(|t| t.trim().eq_ignore_ascii_case("hidden"))
            {
                st.display = DisplayV2::None;
                return st;
            }
            st.display = DisplayV2::InlineBlock;
            st.padding = [6, 8, 6, 8];
            st.background = ColorRgba::WHITE;
            st.border_color = Some(ColorRgba { r: 148, g: 163, b: 184, a: 255 });
            st.border_width = 1;
        }
        _ => {}
    }
    if ua_hidden {
        st.display = DisplayV2::None;
    }
    st
}

fn parse_html_dim(raw: &str, basis: Option<u32>) -> (Option<u32>, Option<f32>) {
    let t = raw.trim();
    if t.is_empty() {
        return (None, None);
    }
    if let Some(pct_s) = t.strip_suffix('%') {
        if let Ok(pct) = pct_s.trim().parse::<f32>() {
            if pct.is_finite() && pct >= 0.0 {
                let px = basis.map(|b| {
                    ((f64::from(b) * f64::from(pct)) / 100.0).round().max(0.0) as u32
                });
                return (px, Some(pct));
            }
        }
        return (None, None);
    }
    let num_s = t.strip_suffix("px").or_else(|| t.strip_suffix("PX")).unwrap_or(t).trim();
    if let Ok(v) = num_s.parse::<f32>() {
        if v.is_finite() && v >= 0.0 {
            return (Some(v.round() as u32), None);
        }
    }
    (None, None)
}

fn parse_html_nonneg_u32(raw: &str) -> Option<u32> {
    parse_html_dim(raw, None).0
}

fn parse_html_bgcolor(raw: &str) -> Option<ColorRgba> {
    let low = raw.trim().to_ascii_lowercase();
    if low.is_empty() {
        return None;
    }
    if let Some(c) = parse_color(&low) {
        return Some(c);
    }
    if (low.len() == 6 || low.len() == 3) && low.bytes().all(|b| b.is_ascii_hexdigit()) {
        return parse_color(&format!("#{low}"));
    }
    None
}

fn apply_html_align(raw: &str, st: &mut StyleV2) {
    let t = raw.trim();
    if t.eq_ignore_ascii_case("center") {
        st.text_align = TextAlign::Center;
    } else if t.eq_ignore_ascii_case("right") {
        st.text_align = TextAlign::Right;
    } else if t.eq_ignore_ascii_case("left") {
        st.text_align = TextAlign::Left;
    }
}

fn find_enclosing_table(doc: &Document, id: NodeId) -> Option<NodeId> {
    let mut cur = doc.node(id).and_then(|n| n.parent);
    for _ in 0..4 {
        let nid = cur?;
        if doc.element(nid).is_some_and(|e| e.tag == "table") {
            return Some(nid);
        }
        cur = doc.node(nid).and_then(|n| n.parent);
    }
    None
}

fn apply_html_presentational_attrs(
    doc: &Document,
    id: NodeId,
    tag: &str,
    pw: u32,
    ph_opt: Option<u32>,
    st: &mut StyleV2,
) {
    match tag {
        "body" => {
            if let Some(c) = doc.get_attr(id, "bgcolor").and_then(parse_html_bgcolor) {
                st.background = c;
            }
        }
        "table" => {
            if let Some(raw) = doc.get_attr(id, "width") {
                let (w, wp) = parse_html_dim(raw, Some(pw));
                if w.is_some() { st.width = w; }
                if wp.is_some() { st.width_pct = wp; }
            }
            if let Some(raw) = doc.get_attr(id, "height") {
                if let (Some(h), _) = parse_html_dim(raw, ph_opt) {
                    st.height = Some(h);
                }
            }
            if let Some(c) = doc.get_attr(id, "bgcolor").and_then(parse_html_bgcolor) {
                st.background = c;
            }
            if let Some(sp) = doc.get_attr(id, "cellspacing").and_then(parse_html_nonneg_u32) {
                st.col_gap = sp;
                st.row_gap = sp;
            }
            let centered = doc
                .get_attr(id, "align")
                .is_some_and(|a| a.trim().eq_ignore_ascii_case("center"))
                || doc
                    .node(id)
                    .and_then(|n| n.parent)
                    .and_then(|pid| doc.element(pid))
                    .is_some_and(|pe| pe.tag == "center");
            if centered {
                st.margin_auto_x = true;
                st.margin_left_auto = true;
                st.margin_right_auto = true;
            }
        }
        "tr" => {
            if let Some(c) = doc.get_attr(id, "bgcolor").and_then(parse_html_bgcolor) {
                st.background = c;
            }
            if let Some(raw) = doc.get_attr(id, "height") {
                if let (Some(h), _) = parse_html_dim(raw, ph_opt) {
                    st.height = Some(h);
                }
            }
            if let Some(a) = doc.get_attr(id, "align") {
                apply_html_align(a, st);
            }
        }
        "td" | "th" => {
            if let Some(tbl_id) = find_enclosing_table(doc, id) {
                let cp_attr = doc.get_attr(tbl_id, "cellpadding");
                if let Some(cp) = cp_attr.and_then(parse_html_nonneg_u32) {
                    st.padding = [cp, cp, cp, cp];
                }
                if let Some(b_raw) = doc.get_attr(tbl_id, "border") {
                    let bw = if b_raw.trim().is_empty() {
                        1
                    } else {
                        parse_html_nonneg_u32(b_raw).unwrap_or(0)
                    };
                    if bw > 0 {
                        st.border_width = 1;
                        st.border_widths = [1; 4];
                        st.border_color = Some(ColorRgba { r: 148, g: 163, b: 184, a: 255 });
                    }
                }
            }
            if let Some(raw) = doc.get_attr(id, "width") {
                let (w, wp) = parse_html_dim(raw, Some(pw));
                if w.is_some() { st.width = w; }
                if wp.is_some() { st.width_pct = wp; }
            }
            if let Some(raw) = doc.get_attr(id, "height") {
                if let (Some(h), _) = parse_html_dim(raw, ph_opt) {
                    st.height = Some(h);
                }
            }
            if let Some(c) = doc.get_attr(id, "bgcolor").and_then(parse_html_bgcolor) {
                st.background = c;
            }
            if let Some(a) = doc.get_attr(id, "align") {
                apply_html_align(a, st);
            }
            if let Some(va) = doc.get_attr(id, "valign") {
                let vt = va.trim();
                if vt.eq_ignore_ascii_case("top") {
                    st.align = AlignV2::Start;
                } else if vt.eq_ignore_ascii_case("middle") {
                    st.align = AlignV2::Center;
                } else if vt.eq_ignore_ascii_case("bottom") {
                    st.align = AlignV2::End;
                }
            }
        }
        _ => {}
    }
}
