//! Box model, positioning, overflow, transform, visibility, and clip declarations.

use crate::css_cascade::{BoxSizingV2, ClearV2, DisplayV2, FloatV2, PositionV2, StyleV2};
use crate::css_props::{parse_aspect_ratio, parse_transform_translate};
use crate::css_values::{
    eval_length_linear, eval_length_px, eval_length_px_opt, expand_edges_4, parse_edges_v2,
    parse_edges_v2_signed, split_top_level,
};

use super::types::{parse_pct_len, ApplyCtx};

fn apply_width_prop(st: &mut StyleV2, low: &str, ctx: &ApplyCtx<'_>) -> bool {
    if matches!(low, "fit-content" | "max-content" | "min-content") {
        st.fit_content = true;
        st.width = None;
        st.width_pct = None;
        st.width_calc = None;
        return true;
    }
    if low == "auto" {
        st.fit_content = false;
        st.width = None;
        st.width_pct = None;
        st.width_calc = None;
        return true;
    }
    let Some(px) = ctx.px_w(st, low) else {
        return false;
    };
    st.fit_content = false;
    st.width = Some(px);
    st.width_pct = parse_pct_len(low);
    st.width_calc = eval_length_linear(low, st.font_size, ctx.env).filter(|c| c.1 != 0.0);
    true
}

fn is_sr_clip_rect(inner: &str) -> bool {
    let sep = if inner.contains(',') { b',' } else { b' ' };
    let parts = split_top_level(inner, sep);
    if parts.len() < 4 {
        return false;
    }
    let parse_px0 = |tok: &str| -> Option<i32> {
        let t = tok.trim();
        if t == "0" {
            return Some(0);
        }
        t.strip_suffix("px")
            .and_then(|n| n.trim().parse::<f32>().ok())
            .map(|v| v.round() as i32)
    };
    let (Some(t), Some(r), Some(b), Some(l)) = (
        parse_px0(parts[0]),
        parse_px0(parts[1]),
        parse_px0(parts[2]),
        parse_px0(parts[3]),
    ) else {
        return false;
    };
    (t == b && l == r) || (t <= 1 && r <= 1 && b <= 1 && l <= 1)
}

fn apply_inset_vertical(st: &mut StyleV2, is_top: bool, tok: &str, ctx: &ApplyCtx<'_>) -> bool {
    let parsed = if tok == "auto" {
        None
    } else if let Some(v) = eval_length_px_opt(tok, ctx.ph_opt, st.font_size, ctx.env) {
        Some(v)
    } else if eval_length_px(tok, 100, st.font_size, ctx.env).is_some() {
        None
    } else {
        return false;
    };
    let pct = if tok == "auto" { None } else { parse_pct_len(tok) };
    if is_top {
        st.top = parsed;
        st.inset_pct[0] = pct;
    } else {
        st.bottom = parsed;
        st.inset_pct[2] = pct;
    }
    true
}

fn apply_inset_horizontal(st: &mut StyleV2, is_left: bool, tok: &str, ctx: &ApplyCtx<'_>) -> bool {
    let parsed = if tok == "auto" {
        None
    } else if let Some(v) = eval_length_px(tok, ctx.pw, st.font_size, ctx.env) {
        Some(v)
    } else {
        return false;
    };
    let pct = if tok == "auto" { None } else { parse_pct_len(tok) };
    if is_left {
        st.left = parsed;
        st.inset_pct[3] = pct;
    } else {
        st.right = parsed;
        st.inset_pct[1] = pct;
    }
    true
}

fn apply_inset_pair(st: &mut StyleV2, low: &str, is_inline: bool, ctx: &ApplyCtx<'_>) -> bool {
    let p = split_top_level(low, b' ');
    if p.is_empty() || p.len() > 2 {
        return false;
    }
    let start = p[0];
    let end = p.get(1).copied().unwrap_or(start);
    let ok_tok =
        |v: &str| v == "auto" || eval_length_px(v, ctx.pw, st.font_size, ctx.env).is_some();
    if !ok_tok(start) || !ok_tok(end) {
        return false;
    }
    if is_inline {
        apply_inset_horizontal(st, true, start, ctx)
            && apply_inset_horizontal(st, false, end, ctx)
    } else {
        apply_inset_vertical(st, true, start, ctx) && apply_inset_vertical(st, false, end, ctx)
    }
}

fn apply_display_position(
    st: &mut StyleV2,
    k: &str,
    low: &str,
    ctx: &ApplyCtx<'_>,
) -> Option<bool> {
    match k {
        "display" => {
            if low == "inherit" {
                st.display = ctx.parent_display;
                st.inline_flex = ctx.parent_inline_flex;
                return Some(true);
            }
            let disp = match low {
                "none" => DisplayV2::None,
                // CSS Display 3 / Cascade 4: initial value of `display` is `inline`;
                // `display` is non-inherited so `unset` == `initial`, while `revert`
                // restores the element's HTML5 UA default display from `ApplyCtx`.
                "inline" | "initial" | "unset" => DisplayV2::Inline,
                "revert" => {
                    if ctx.tag.is_empty() {
                        DisplayV2::Inline
                    } else {
                        ctx.ua_display
                    }
                }
                "inline-block" => DisplayV2::InlineBlock,
                "flex" | "inline-flex" => DisplayV2::Flex,
                "grid" | "inline-grid" => DisplayV2::Grid,
                "table" => DisplayV2::Table,
                "inline-table" => DisplayV2::InlineTable,
                "table-row-group" => DisplayV2::TableRowGroup,
                "table-header-group" => DisplayV2::TableHeaderGroup,
                "table-footer-group" => DisplayV2::TableFooterGroup,
                "table-row" => DisplayV2::TableRow,
                "table-cell" => DisplayV2::TableCell,
                "table-caption" => DisplayV2::TableCaption,
                "table-column-group" => DisplayV2::TableColumnGroup,
                "table-column" => DisplayV2::TableColumn,
                "contents" => DisplayV2::Contents,
                "block" | "flow-root" | "list-item" => DisplayV2::Block,
                _ => return Some(false),
            };
            st.inline_flex = low == "inline-flex";
            st.display = disp;
            Some(true)
        }
        "position" => {
            st.position = match low {
                "static" => PositionV2::Static,
                "relative" => PositionV2::Relative,
                "absolute" => PositionV2::Absolute,
                "fixed" => PositionV2::Fixed,
                "sticky" => PositionV2::Sticky,
                _ => return Some(false),
            };
            Some(true)
        }
        "top" | "inset-block-start" | "bottom" | "inset-block-end" => Some(
            apply_inset_vertical(st, matches!(k, "top" | "inset-block-start"), low, ctx),
        ),
        "left" | "inset-inline-start" | "right" | "inset-inline-end" => Some(
            apply_inset_horizontal(st, matches!(k, "left" | "inset-inline-start"), low, ctx),
        ),
        "inset-block" => Some(apply_inset_pair(st, low, false, ctx)),
        "inset-inline" => Some(apply_inset_pair(st, low, true, ctx)),
        "inset" => {
            let p = split_top_level(low, b' ');
            if p.is_empty() || p.len() > 4 {
                return Some(false);
            }
            let valid = p.iter().all(|v| {
                *v == "auto" || eval_length_px(v, ctx.pw, st.font_size, ctx.env).is_some()
            });
            if !valid {
                return Some(false);
            }
            let t_tok = p.first();
            let r_tok = p.get(1).or_else(|| p.first());
            let b_tok = p.get(2).or_else(|| p.first());
            let l_tok = p.get(3).or_else(|| p.get(1)).or_else(|| p.first());
            st.top = t_tok.and_then(|v| eval_length_px_opt(v, ctx.ph_opt, st.font_size, ctx.env));
            st.right = r_tok.and_then(|v| eval_length_px(v, ctx.pw, st.font_size, ctx.env));
            st.bottom =
                b_tok.and_then(|v| eval_length_px_opt(v, ctx.ph_opt, st.font_size, ctx.env));
            st.left = l_tok.and_then(|v| eval_length_px(v, ctx.pw, st.font_size, ctx.env));
            st.inset_pct = [
                t_tok.and_then(|v| parse_pct_len(v)),
                r_tok.and_then(|v| parse_pct_len(v)),
                b_tok.and_then(|v| parse_pct_len(v)),
                l_tok.and_then(|v| parse_pct_len(v)),
            ];
            Some(true)
        }
        "z-index" => {
            if low == "auto" {
                st.z_index = 0;
                st.z_index_auto = true;
                Some(true)
            } else if let Some(z) = parse_z_index_int(low) {
                st.z_index = z;
                st.z_index_auto = false;
                Some(true)
            } else if (low.starts_with("calc(")
                || low.starts_with("min(")
                || low.starts_with("max(")
                || low.starts_with("clamp("))
                && !low
                    .as_bytes()
                    .windows(2)
                    .any(|w| w[0].is_ascii_digit() && (w[1].is_ascii_alphabetic() || w[1] == b'%'))
            {
                let Some(z) = eval_length_px(low, 0, st.font_size, ctx.env) else {
                    return Some(false);
                };
                st.z_index = z;
                st.z_index_auto = false;
                Some(true)
            } else {
                Some(false)
            }
        }
        "float" => match low {
            "none" => {
                st.float_mode = FloatV2::None;
                Some(true)
            }
            "left" | "inline-start" => {
                st.float_mode = FloatV2::Left;
                Some(true)
            }
            "right" | "inline-end" => {
                st.float_mode = FloatV2::Right;
                Some(true)
            }
            _ => Some(false),
        },
        "clear" => match low {
            "none" => {
                st.clear_mode = ClearV2::None;
                Some(true)
            }
            "left" | "inline-start" => {
                st.clear_mode = ClearV2::Left;
                Some(true)
            }
            "right" | "inline-end" => {
                st.clear_mode = ClearV2::Right;
                Some(true)
            }
            "both" => {
                st.clear_mode = ClearV2::Both;
                Some(true)
            }
            _ => Some(false),
        },
        _ => None,
    }
}

fn apply_margin_side(st: &mut StyleV2, idx: usize, tok: &str, ctx: &ApplyCtx<'_>) -> bool {
    let is_x = matches!(idx, 1 | 3);
    let set_auto = |st: &mut StyleV2, v: bool| {
        match idx {
            0 => st.margin_top_auto = v,
            1 => st.margin_right_auto = v,
            2 => st.margin_bottom_auto = v,
            _ => st.margin_left_auto = v,
        }
        if is_x {
            st.margin_auto_x = st.margin_left_auto && st.margin_right_auto;
        }
    };
    if tok == "auto" {
        st.margin[idx] = 0;
        st.margin_pct[idx] = None;
        set_auto(st, true);
        return true;
    }
    let resolved = if is_x {
        eval_length_px(tok, ctx.pw, st.font_size, ctx.env)
    } else {
        eval_length_px_opt(tok, ctx.ph_opt, st.font_size, ctx.env)
    };
    if let Some(v) = resolved {
        st.margin[idx] = v;
        st.margin_pct[idx] = parse_pct_len(tok);
        set_auto(st, false);
        true
    } else if !is_x && eval_length_px(tok, 100, st.font_size, ctx.env).is_some() {
        st.margin[idx] = 0;
        st.margin_pct[idx] = parse_pct_len(tok);
        set_auto(st, false);
        true
    } else {
        false
    }
}

fn apply_margin_pair(
    st: &mut StyleV2,
    low: &str,
    idx_start: usize,
    idx_end: usize,
    ctx: &ApplyCtx<'_>,
) -> bool {
    let toks = split_top_level(low, b' ');
    if toks.is_empty() || toks.len() > 2 {
        return false;
    }
    let start_tok = toks[0];
    let end_tok = toks.get(1).copied().unwrap_or(start_tok);
    let is_x = matches!(idx_start, 1 | 3);
    let valid = [start_tok, end_tok].iter().all(|t| {
        *t == "auto"
            || if is_x {
                eval_length_px(t, ctx.pw, st.font_size, ctx.env).is_some()
            } else {
                eval_length_px_opt(t, ctx.ph_opt, st.font_size, ctx.env).is_some()
                    || eval_length_px(t, 100, st.font_size, ctx.env).is_some()
            }
    });
    if !valid {
        return false;
    }
    apply_margin_side(st, idx_start, start_tok, ctx)
        && apply_margin_side(st, idx_end, end_tok, ctx)
}

fn apply_padding_pair(
    st: &mut StyleV2,
    low: &str,
    is_inline: bool,
    ctx: &ApplyCtx<'_>,
) -> bool {
    let toks = split_top_level(low, b' ');
    if toks.is_empty() || toks.len() > 2 {
        return false;
    }
    let start_tok = toks[0];
    let end_tok = toks.get(1).copied().unwrap_or(start_tok);
    let resolve = |t: &str| {
        if is_inline { ctx.px_w(st, t) } else { ctx.px_h_or_100(st, t) }
    };
    let (Some(v_start), Some(v_end)) = (resolve(start_tok), resolve(end_tok)) else {
        return false;
    };
    let (idx_start, idx_end) = if is_inline { (3, 1) } else { (0, 2) };
    st.padding[idx_start] = v_start;
    st.padding_pct[idx_start] = parse_pct_len(start_tok);
    st.padding[idx_end] = v_end;
    st.padding_pct[idx_end] = parse_pct_len(end_tok);
    true
}

fn apply_margin_padding(st: &mut StyleV2, k: &str, low: &str, ctx: &ApplyCtx<'_>) -> Option<bool> {
    match k {
        "margin" => {
            let toks = split_top_level(low, b' ');
            if toks.is_empty() || toks.len() > 4 {
                return Some(false);
            }
            let valid = toks.iter().all(|t| {
                *t == "auto" || eval_length_px(t, ctx.pw, st.font_size, ctx.env).is_some()
            });
            if !valid {
                return Some(false);
            }
            let (t_auto, r_auto, b_auto, l_auto) = match toks.len() {
                1 => {
                    let a = toks[0] == "auto";
                    (a, a, a, a)
                }
                2 => (toks[0] == "auto", toks[1] == "auto", toks[0] == "auto", toks[1] == "auto"),
                3 => (toks[0] == "auto", toks[1] == "auto", toks[2] == "auto", toks[1] == "auto"),
                4 => (toks[0] == "auto", toks[1] == "auto", toks[2] == "auto", toks[3] == "auto"),
                _ => (false, false, false, false),
            };
            st.margin_top_auto = t_auto;
            st.margin_bottom_auto = b_auto;
            st.margin_left_auto = l_auto;
            st.margin_right_auto = r_auto;
            st.margin_auto_x = l_auto && r_auto;
            st.margin = parse_edges_v2_signed(low, ctx.pw, st.font_size, ctx.env);
            let mpcts: Vec<Option<f32>> = toks.iter().map(|t| parse_pct_len(t)).collect();
            st.margin_pct = expand_edges_4(&mpcts, None);
            Some(true)
        }
        "margin-top" | "margin-block-start" => Some(apply_margin_side(st, 0, low, ctx)),
        "margin-bottom" | "margin-block-end" => Some(apply_margin_side(st, 2, low, ctx)),
        "margin-right" | "margin-inline-end" => Some(apply_margin_side(st, 1, low, ctx)),
        "margin-left" | "margin-inline-start" => Some(apply_margin_side(st, 3, low, ctx)),
        "margin-inline" => Some(apply_margin_pair(st, low, 3, 1, ctx)),
        "margin-block" => Some(apply_margin_pair(st, low, 0, 2, ctx)),
        "padding" => {
            let toks = split_top_level(low, b' ');
            if toks.is_empty()
                || toks.len() > 4
                || !toks
                    .iter()
                    .all(|t| eval_length_px(t, ctx.pw, st.font_size, ctx.env).is_some())
            {
                return Some(false);
            }
            st.padding = parse_edges_v2(low, ctx.pw, st.font_size, ctx.env);
            let ppcts: Vec<Option<f32>> = toks.iter().map(|t| parse_pct_len(t)).collect();
            st.padding_pct = expand_edges_4(&ppcts, None);
            Some(true)
        }
        "padding-top" | "padding-block-start" | "padding-bottom" | "padding-block-end" => {
            let idx = if matches!(k, "padding-top" | "padding-block-start") { 0 } else { 2 };
            let Some(v) = ctx.px_h_or_100(st, low) else {
                return Some(false);
            };
            st.padding[idx] = v;
            st.padding_pct[idx] = parse_pct_len(low);
            Some(true)
        }
        "padding-right" | "padding-inline-end" | "padding-left" | "padding-inline-start" => {
            let idx = if matches!(k, "padding-right" | "padding-inline-end") { 1 } else { 3 };
            let Some(v) = ctx.px_w(st, low) else {
                return Some(false);
            };
            st.padding[idx] = v;
            st.padding_pct[idx] = parse_pct_len(low);
            Some(true)
        }
        "padding-inline" => Some(apply_padding_pair(st, low, true, ctx)),
        "padding-block" => Some(apply_padding_pair(st, low, false, ctx)),
        _ => None,
    }
}

fn apply_sizing(st: &mut StyleV2, k: &str, low: &str, ctx: &ApplyCtx<'_>) -> Option<bool> {
    match k {
        "box-sizing" => match low {
            "content-box" => {
                st.box_sizing = BoxSizingV2::ContentBox;
                Some(true)
            }
            "border-box" => {
                st.box_sizing = BoxSizingV2::BorderBox;
                Some(true)
            }
            _ => Some(false),
        },
        "width" => Some(apply_width_prop(st, low, ctx)),
        "height" => {
            if matches!(low, "auto" | "fit-content" | "max-content" | "min-content") {
                st.height = None;
                st.height_pct = None;
                st.height_calc = None;
                Some(true)
            } else if let Some(h) = ctx.px_h(st, low) {
                st.height = Some(h);
                st.height_pct = parse_pct_len(low);
                st.height_calc =
                    eval_length_linear(low, st.font_size, ctx.env).filter(|c| c.1 != 0.0);
                Some(true)
            } else if eval_length_px(low, 100, st.font_size, ctx.env).is_some() {
                st.height = None;
                st.height_pct = parse_pct_len(low);
                st.height_calc =
                    eval_length_linear(low, st.font_size, ctx.env).filter(|c| c.1 != 0.0);
                Some(true)
            } else {
                Some(false)
            }
        }
        "max-width" => {
            if low == "none" {
                st.max_width = None;
                st.max_width_pct = None;
                Some(true)
            } else if let Some(mx) = ctx.px_w(st, low) {
                st.max_width = Some(mx);
                st.max_width_pct = parse_pct_len(low);
                Some(true)
            } else {
                Some(false)
            }
        }
        "min-width" => {
            if low == "auto" {
                st.min_width = None;
                st.min_width_pct = None;
                Some(true)
            } else if let Some(mn) = ctx.px_w(st, low) {
                st.min_width = Some(mn);
                st.min_width_pct = parse_pct_len(low);
                Some(true)
            } else {
                Some(false)
            }
        }
        "min-height" => {
            if matches!(low, "auto" | "none") {
                st.min_height = None;
                st.min_height_pct = None;
                Some(true)
            } else if let Some(h) = ctx.px_h(st, low) {
                st.min_height = Some(h);
                st.min_height_pct = parse_pct_len(low);
                Some(true)
            } else if eval_length_px(low, 100, st.font_size, ctx.env).is_some() {
                st.min_height = None;
                st.min_height_pct = parse_pct_len(low);
                Some(true)
            } else {
                Some(false)
            }
        }
        "max-height" => {
            if matches!(low, "none" | "initial" | "unset") {
                st.max_height = None;
                st.max_height_pct = None;
                Some(true)
            } else if let Some(h) = ctx.px_h(st, low) {
                st.max_height = Some(h);
                st.max_height_pct = parse_pct_len(low);
                Some(true)
            } else if eval_length_px(low, 100, st.font_size, ctx.env).is_some() {
                st.max_height = None;
                st.max_height_pct = parse_pct_len(low);
                Some(true)
            } else {
                Some(false)
            }
        }
        _ => None,
    }
}

fn apply_effects_clip(st: &mut StyleV2, k: &str, low: &str, ctx: &ApplyCtx<'_>) -> Option<bool> {
    match k {
        "overflow" => {
            let toks = split_top_level(low, b' ');
            if toks.is_empty()
                || toks.len() > 2
                || !toks
                    .iter()
                    .all(|t| matches!(*t, "visible" | "hidden" | "clip" | "scroll" | "auto"))
            {
                return Some(false);
            }
            st.overflow_hidden = toks
                .iter()
                .any(|t| matches!(*t, "hidden" | "clip" | "scroll" | "auto"));
            Some(true)
        }
        "overflow-x" | "overflow-y" => {
            if !matches!(low, "visible" | "hidden" | "clip" | "scroll" | "auto") {
                return Some(false);
            }
            if matches!(low, "hidden" | "clip" | "scroll" | "auto") {
                st.overflow_hidden = true;
            }
            Some(true)
        }
        "text-overflow" => match low {
            "ellipsis" => {
                st.text_ellipsis = true;
                Some(true)
            }
            "clip" => {
                st.text_ellipsis = false;
                Some(true)
            }
            _ => Some(false),
        },
        "aspect-ratio" => {
            if low == "auto" {
                st.aspect_ratio = None;
                Some(true)
            } else if let Some(ar) = parse_aspect_ratio(low) {
                st.aspect_ratio = Some(ar);
                Some(true)
            } else {
                Some(false)
            }
        }
        "transform" | "-webkit-transform" => {
            if low == "none" {
                st.transform_tx = 0;
                st.transform_ty = 0;
                st.transform_tx_pct = 0;
                st.transform_ty_pct = 0;
                st.has_transform = false;
                Some(true)
            } else {
                let (tx, ty, txp, typ, has) =
                    parse_transform_translate(low, ctx.pw, ctx.ph_fb(), st.font_size, ctx.env);
                if !has {
                    return Some(false);
                }
                st.transform_tx = tx;
                st.transform_ty = ty;
                st.transform_tx_pct = txp;
                st.transform_ty_pct = typ;
                st.has_transform = true;
                Some(true)
            }
        }
        "opacity" => {
            let parsed = if let Some(p) = low.strip_suffix('%') {
                p.trim().parse::<f32>().ok().map(|v| v / 100.0)
            } else {
                low.parse::<f32>().ok()
            };
            let Some(v) = parsed.filter(|n| n.is_finite()) else {
                return Some(false);
            };
            st.opacity = if v < 0.0 { 0.0 } else if v > 1.0 { 1.0 } else { v };
            Some(true)
        }
        "visibility" => match low {
            "visible" => {
                st.visibility_hidden = false;
                Some(true)
            }
            "hidden" | "collapse" => {
                st.visibility_hidden = true;
                Some(true)
            }
            "inherit" => {
                st.visibility_hidden = ctx.parent_vis_hidden;
                Some(true)
            }
            _ => Some(false),
        },
        "clip" => {
            if low == "auto" {
                st.sr_clip_hidden = false;
                Some(true)
            } else if let Some(inner) = low.strip_prefix("rect(").and_then(|s| s.strip_suffix(')'))
            {
                if is_sr_clip_rect(inner) {
                    st.sr_clip_hidden = true;
                    Some(true)
                } else {
                    Some(false)
                }
            } else {
                Some(false)
            }
        }
        "clip-path" => {
            if low == "none" {
                st.sr_clip_hidden = false;
                Some(true)
            } else if low.starts_with("inset(50%") || low.starts_with("inset(100%") {
                st.sr_clip_hidden = true;
                Some(true)
            } else {
                Some(false)
            }
        }
        _ => None,
    }
}

fn saturate_i128_to_i32(v: i128) -> i32 {
    if v > i32::MAX as i128 {
        i32::MAX
    } else if v < i32::MIN as i128 {
        i32::MIN
    } else {
        v as i32
    }
}

fn parse_z_index_int(low: &str) -> Option<i32> {
    if let Ok(z) = low.parse::<i128>() {
        return Some(saturate_i128_to_i32(z));
    }
    let (neg, digits) = if let Some(rest) = low.strip_prefix('-') {
        (true, rest)
    } else if let Some(rest) = low.strip_prefix('+') {
        (false, rest)
    } else {
        (false, low)
    };
    if !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()) {
        return Some(if neg { i32::MIN } else { i32::MAX });
    }
    None
}

fn is_css_time_tok(tok: &str) -> bool {
    let num = tok
        .strip_suffix("ms")
        .or_else(|| tok.strip_suffix('s'))
        .unwrap_or("");
    !num.is_empty() && num.parse::<f32>().is_ok_and(|v| v.is_finite())
}

fn parse_anim_name_tok(tok: &str) -> Option<&str> {
    let b = tok.as_bytes();
    let inner = if b.len() >= 2 && ((b[0] == b'"' && b[b.len() - 1] == b'"') || (b[0] == b'\'' && b[b.len() - 1] == b'\'')) {
        tok.get(1..tok.len() - 1).unwrap_or("").trim()
    } else {
        tok.trim()
    };
    (!inner.is_empty() && !inner.contains('(') && !inner.contains(')')).then_some(inner)
}

fn is_non_name_anim_kw(tok: &str) -> bool {
    matches!(
        tok,
        "linear"
            | "ease"
            | "ease-in"
            | "ease-out"
            | "ease-in-out"
            | "step-start"
            | "step-end"
            | "running"
            | "paused"
            | "normal"
            | "reverse"
            | "alternate"
            | "alternate-reverse"
            | "forwards"
            | "backwards"
            | "both"
            | "none"
            | "infinite"
            | "replace"
            | "add"
            | "accumulate"
            | "auto"
            | "initial"
            | "unset"
            | "inherit"
            | "revert"
            | "revert-layer"
    )
}

fn is_iter_count_num(tok: &str) -> bool {
    tok.parse::<f32>().is_ok_and(|v| v.is_finite() && v >= 0.0)
}

fn parse_anim_fill_tok(tok: &str) -> Option<bool> {
    match tok {
        "forwards" | "both" => Some(true),
        "none" | "backwards" => Some(false),
        _ => None,
    }
}

fn parse_anim_dir_tok(tok: &str) -> Option<bool> {
    match tok {
        "reverse" | "alternate-reverse" => Some(true),
        "normal" | "alternate" => Some(false),
        _ => None,
    }
}

fn last_anim_item(low: &str) -> &str {
    split_top_level(low, b',')
        .into_iter()
        .map(str::trim)
        .rfind(|s| !s.is_empty())
        .unwrap_or("")
}

fn apply_anim_prop(st: &mut StyleV2, k: &str, low: &str) -> Option<bool> {
    match k {
        "animation-name" | "-webkit-animation-name" => {
            let item = last_anim_item(low);
            if item.is_empty() || item == "inherit" {
                return Some(false);
            }
            if matches!(item, "none" | "initial" | "unset" | "revert" | "revert-layer") {
                st.anim_name = None;
                return Some(true);
            }
            let Some(name) = parse_anim_name_tok(item) else {
                return Some(false);
            };
            st.anim_name = Some(name.to_string());
            Some(true)
        }
        "animation-fill-mode" | "-webkit-animation-fill-mode" => {
            let item = last_anim_item(low);
            if matches!(item, "initial" | "unset" | "revert" | "revert-layer") {
                st.anim_fill_forwards = false;
                return Some(true);
            }
            let fill = parse_anim_fill_tok(item)?;
            st.anim_fill_forwards = fill;
            Some(true)
        }
        "animation-direction" | "-webkit-animation-direction" => {
            let item = last_anim_item(low);
            if matches!(item, "initial" | "unset" | "revert" | "revert-layer") {
                st.anim_reverse = false;
                return Some(true);
            }
            let rev = parse_anim_dir_tok(item)?;
            st.anim_reverse = rev;
            Some(true)
        }
        "animation-iteration-count" | "-webkit-animation-iteration-count" => {
            let item = last_anim_item(low);
            if item == "infinite" {
                st.anim_infinite = true;
                Some(true)
            } else if matches!(item, "initial" | "unset" | "revert" | "revert-layer")
                || is_iter_count_num(item)
            {
                st.anim_infinite = false;
                Some(true)
            } else {
                Some(false)
            }
        }
        "animation" | "-webkit-animation" => {
            let item = last_anim_item(low);
            if item.is_empty() {
                return Some(false);
            }
            if matches!(item, "none" | "initial" | "unset" | "revert" | "revert-layer") {
                st.anim_name = None;
                st.anim_fill_forwards = false;
                st.anim_reverse = false;
                st.anim_infinite = false;
                return Some(true);
            }
            let (mut name, mut fill, mut rev, mut inf) = (None, false, false, false);
            for tok in split_top_level(item, b' ') {
                if tok.contains('(') || is_css_time_tok(tok) {
                    continue;
                }
                if tok == "infinite" {
                    inf = true;
                } else if is_iter_count_num(tok) {
                    inf = false;
                } else if let Some(f) = parse_anim_fill_tok(tok) {
                    fill = f;
                } else if let Some(r) = parse_anim_dir_tok(tok) {
                    rev = r;
                } else if is_non_name_anim_kw(tok) {
                    continue;
                } else if name.is_none() {
                    if let Some(cand) = parse_anim_name_tok(tok) {
                        name = Some(cand);
                    }
                }
            }
            st.anim_name = name.map(str::to_string);
            st.anim_fill_forwards = fill;
            st.anim_reverse = rev;
            st.anim_infinite = inf;
            Some(true)
        }
        _ => None,
    }
}

pub(super) fn apply_layout_prop(
    st: &mut StyleV2,
    k: &str,
    low: &str,
    ctx: &ApplyCtx<'_>,
) -> Option<bool> {
    apply_display_position(st, k, low, ctx)
        .or_else(|| apply_margin_padding(st, k, low, ctx))
        .or_else(|| apply_sizing(st, k, low, ctx))
        .or_else(|| apply_effects_clip(st, k, low, ctx))
        .or_else(|| apply_anim_prop(st, k, low))
}
