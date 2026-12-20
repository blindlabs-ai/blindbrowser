//! CSS3 V2 property declaration application helper and CSS.supports SSOT.

mod flex_grid;
mod layout_props;
mod types;
mod visual_text;

use crate::css_cascade::{DisplayV2, StyleV2};
use crate::css_layout::ColorRgba;
use crate::css_selectors::MediaEnv;

use flex_grid::apply_flex_grid_prop;
use layout_props::apply_layout_prop;
use types::ApplyCtx;
use visual_text::apply_visual_text_prop;

pub(crate) fn apply_decl_v2(
    st: &mut StyleV2,
    tag: &str,
    ua_display: DisplayV2,
    k: &str,
    raw: &str,
    pw: u32,
    ph_opt: Option<u32>,
    parent: &StyleV2,
    env: &MediaEnv,
) {
    let ctx = ApplyCtx {
        tag,
        ua_display,
        pw,
        ph_opt,
        parent_fs: parent.font_size,
        parent_display: parent.display,
        parent_inline_flex: parent.inline_flex,
        parent_vis_hidden: parent.visibility_hidden,
        parent_color: parent.color,
        parent_color_scheme: parent.color_scheme,
        env,
    };
    let _ = apply_decl_v2_checked(st, k, raw, &ctx);
}

fn strip_important_suffix(val: &str) -> &str {
    let v_trim = val.trim();
    let tail_start = v_trim.len().saturating_sub(10);
    if v_trim.len() >= 10
        && v_trim.get(tail_start..).is_some_and(|s| s.eq_ignore_ascii_case("!important"))
    {
        v_trim.get(..tail_start).unwrap_or("").trim()
    } else {
        v_trim
    }
}

pub fn css_supports_declaration(prop: &str, val: &str) -> bool {
    let p_trim = prop.trim();
    if p_trim.is_empty() || p_trim.bytes().any(|b| b.is_ascii_whitespace()) {
        return false;
    }
    let v_trim = strip_important_suffix(val);
    if v_trim.is_empty() {
        return false;
    }
    if p_trim.starts_with("--") {
        return p_trim.len() > 2
            && p_trim
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_' || b >= 0x80);
    }
    let key = p_trim.to_ascii_lowercase();
    let mut st = StyleV2::default();
    let env = MediaEnv::new(1280, 720);
    let ctx = ApplyCtx {
        tag: "div",
        ua_display: DisplayV2::Block,
        pw: 1280,
        ph_opt: Some(720),
        parent_fs: 16,
        parent_display: DisplayV2::Block,
        parent_inline_flex: false,
        parent_vis_hidden: false,
        parent_color: ColorRgba::BLACK,
        parent_color_scheme: None,
        env: &env,
    };
    apply_decl_v2_checked(&mut st, &key, v_trim, &ctx)
}

fn scan_supports_parens(
    bytes: &[u8],
    mut i: usize,
    mut depth: usize,
    find_top_colon: bool,
) -> Option<(usize, Option<usize>)> {
    let mut colon_pos = None;
    let mut quote = 0u8;
    let mut esc = false;
    while i < bytes.len() {
        let b = bytes[i];
        if esc {
            esc = false;
        } else if quote != 0 {
            if b == b'\\' {
                esc = true;
            } else if b == quote {
                quote = 0;
            }
        } else if b == b'"' || b == b'\'' {
            quote = b;
        } else if b == b'(' {
            depth = depth.saturating_add(1);
        } else if b == b')' {
            if depth == 0 {
                return None;
            }
            depth = depth.saturating_sub(1);
            if !find_top_colon && depth == 0 {
                return Some((i, colon_pos));
            }
        } else if find_top_colon && depth == 0 && b == b':' && colon_pos.is_none() {
            colon_pos = Some(i);
        }
        i = i.saturating_add(1);
    }
    if find_top_colon && depth == 0 && quote == 0 && !esc {
        Some((bytes.len(), colon_pos))
    } else {
        None
    }
}

fn eval_supports_decl(decl: &str) -> Option<bool> {
    let (_, colon_pos) = scan_supports_parens(decl.as_bytes(), 0, 0, true)?;
    let idx = colon_pos?;
    let prop = decl.get(..idx)?.trim();
    let val = decl.get(idx.saturating_add(1)..)?;
    Some(css_supports_declaration(prop, val))
}

struct SupportsParser<'a> {
    src: &'a str,
    pos: usize,
}

impl<'a> SupportsParser<'a> {
    fn skip_ws(&mut self) {
        let bytes = self.src.as_bytes();
        while self.pos < bytes.len() && bytes[self.pos].is_ascii_whitespace() {
            self.pos = self.pos.saturating_add(1);
        }
    }

    fn consume_kw(&mut self, kw: &str) -> bool {
        let rest = &self.src[self.pos..];
        if rest.len() < kw.len() || !rest[..kw.len()].eq_ignore_ascii_case(kw) {
            return false;
        }
        let next = rest.as_bytes().get(kw.len()).copied();
        if matches!(next, Some(b) if b.is_ascii_whitespace() || b == b'(') {
            self.pos = self.pos.saturating_add(kw.len());
            true
        } else {
            false
        }
    }

    fn parse_condition(&mut self, depth: usize) -> Option<bool> {
        if depth > 16 {
            return None;
        }
        self.skip_ws();
        let mut acc = self.parse_negatable(depth)?;
        let mut mode: Option<bool> = None;
        loop {
            self.skip_ws();
            if self.consume_kw("and") {
                if mode == Some(false) {
                    return None;
                }
                mode = Some(true);
                let rhs = self.parse_negatable(depth)?;
                acc = acc && rhs;
            } else if self.consume_kw("or") {
                if mode == Some(true) {
                    return None;
                }
                mode = Some(false);
                let rhs = self.parse_negatable(depth)?;
                acc = acc || rhs;
            } else {
                break;
            }
        }
        Some(acc)
    }

    fn parse_negatable(&mut self, depth: usize) -> Option<bool> {
        self.skip_ws();
        if self.consume_kw("not") {
            return Some(!self.parse_in_parens(depth)?);
        }
        self.parse_in_parens(depth)
    }

    fn parse_in_parens(&mut self, depth: usize) -> Option<bool> {
        self.skip_ws();
        let bytes = self.src.as_bytes();
        if bytes.get(self.pos) != Some(&b'(') {
            let start = self.pos;
            while self.pos < bytes.len() {
                let b = bytes[self.pos];
                if b.is_ascii_alphanumeric() || b == b'-' || b == b'_' {
                    self.pos = self.pos.saturating_add(1);
                } else {
                    break;
                }
            }
            if self.pos > start && bytes.get(self.pos) == Some(&b'(') {
                let (close, _) = scan_supports_parens(bytes, self.pos + 1, 1, false)?;
                self.pos = close.saturating_add(1);
                return Some(false);
            }
            return None;
        }
        let open_end = self.pos.saturating_add(1);
        self.pos = open_end;
        self.skip_ws();
        let starts_nested = bytes.get(self.pos) == Some(&b'(')
            || self.src[self.pos..].get(..3).is_some_and(|p| {
                p.eq_ignore_ascii_case("not")
                    && matches!(
                        bytes.get(self.pos + 3).copied(),
                        Some(b) if b.is_ascii_whitespace() || b == b'('
                    )
            });
        if starts_nested {
            let val = self.parse_condition(depth.saturating_add(1))?;
            self.skip_ws();
            if bytes.get(self.pos) == Some(&b')') {
                self.pos = self.pos.saturating_add(1);
                return Some(val);
            }
            return None;
        }
        let (close, _) = scan_supports_parens(bytes, open_end, 1, false)?;
        let inner = &self.src[open_end..close];
        self.pos = close.saturating_add(1);
        Some(eval_supports_decl(inner).unwrap_or(false))
    }
}

pub fn css_supports_condition(cond: &str) -> bool {
    let trimmed = cond.trim();
    if trimmed.is_empty() {
        return false;
    }
    let mut parser = SupportsParser { src: trimmed, pos: 0 };
    if let Some(res) = parser.parse_condition(0) {
        parser.skip_ws();
        if parser.pos == trimmed.len() {
            return res;
        }
    }
    false
}

fn apply_decl_v2_checked(st: &mut StyleV2, k: &str, raw: &str, ctx: &ApplyCtx<'_>) -> bool {
    let low = raw.trim().to_ascii_lowercase();
    if low.is_empty() {
        return false;
    }
    apply_layout_prop(st, k, &low, ctx)
        .or_else(|| apply_flex_grid_prop(st, k, &low, raw, ctx))
        .or_else(|| apply_visual_text_prop(st, k, &low, raw.trim(), ctx))
        .unwrap_or(false)
}
