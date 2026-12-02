//! Box model, positioning, overflow, transform, visibility, and clip declarations.

use crate::css_cascade::{BoxSizingV2, ClearV2, DisplayV2, FloatV2, PositionV2, StyleV2};
use crate::css_props::{parse_aspect_ratio, parse_transform_translate};
use crate::css_values::{eval_length_px, eval_length_px_opt, parse_edges_v2, split_top_level};

use super::types::{parse_pct_len, ApplyCtx};

fn apply_width_prop(st: &mut StyleV2, low: &str, ctx: &ApplyCtx<'_>) -> bool {
    if matches!(low, "fit-content" | "max-content" | "min-content") {
        st.fit_content = true;
        st.width = None;
        st.width_pct = None;
        return true;
    }
    if low == "auto" {
        st.fit_content = false;
        st.width = None;
        st.width_pct = None;
        return true;
    }
    let Some(px) = ctx.px_w(st, low) else {
        return false;
    };
    st.fit_content = false;
    st.width = Some(px);
    st.width_pct = parse_pct_len(low);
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

fn apply_display_position(
    st: &mut StyleV2,
    k: &str,
    low: &str,
    ctx: &ApplyCtx<'_>,
) -> Option<bool> {
    match k {
        "display" => {
            let disp = match low {
                "none" => DisplayV2::None,
                "inline" => DisplayV2::Inline,
                "inline-block" => DisplayV2::InlineBlock,
                "flex" | "inline-flex" => DisplayV2::Flex,
                "grid" | "inline-grid" => DisplayV2::Grid,
                "table" => DisplayV2::Table,
                "table-row" => DisplayV2::TableRow,
                "table-cell" => DisplayV2::TableCell,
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
        "top" | "bottom" => {
            let parsed = if low == "auto" {
                None
            } else if let Some(v) = eval_length_px_opt(low, ctx.ph_opt, st.font_size, ctx.env) {
                Some(v)
            } else if eval_length_px(low, 100, st.font_size, ctx.env).is_some() {
                None
            } else {
                return Some(false);
            };
            if k == "top" {
                st.top = parsed;
            } else {
                st.bottom = parsed;
            }
            Some(true)
        }
        "left" | "right" => {
            let parsed = if low == "auto" {
                None
            } else if let Some(v) = eval_length_px(low, ctx.pw, st.font_size, ctx.env) {
                Some(v)
            } else {
                return Some(false);
            };
            if k == "left" {
                st.left = parsed;
            } else {
                st.right = parsed;
            }
            Some(true)
        }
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
            Some(true)
        }
        "z-index" => {
            if low == "auto" {
                st.z_index = 0;
                st.z_index_auto = true;
                Some(true)
            } else if let Ok(z) = low.parse::<i32>() {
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
            let (l_auto, r_auto) = match toks.len() {
                1 => (toks[0] == "auto", toks[0] == "auto"),
                2 | 3 => (toks[1] == "auto", toks[1] == "auto"),
                4 => (toks[3] == "auto", toks[1] == "auto"),
                _ => (false, false),
            };
            st.margin_left_auto = l_auto;
            st.margin_right_auto = r_auto;
            st.margin_auto_x = l_auto && r_auto;
            st.margin = parse_edges_v2(low, ctx.pw, st.font_size, ctx.env);
            Some(true)
        }
        "margin-top" | "margin-bottom" => {
            let idx = if k == "margin-top" { 0 } else { 2 };
            if low == "auto" {
                st.margin[idx] = 0;
                Some(true)
            } else if let Some(v) = ctx.px_h(st, low) {
                st.margin[idx] = v;
                Some(true)
            } else {
                Some(eval_length_px(low, 100, st.font_size, ctx.env).is_some())
            }
        }
        "margin-right" => {
            if low == "auto" {
                st.margin_right_auto = true;
                st.margin_auto_x = st.margin_left_auto && st.margin_right_auto;
                Some(true)
            } else if let Some(v) = ctx.px_w(st, low) {
                st.margin_right_auto = false;
                st.margin_auto_x = false;
                st.margin[1] = v;
                Some(true)
            } else {
                Some(false)
            }
        }
        "margin-left" => {
            if low == "auto" {
                st.margin_left_auto = true;
                st.margin_auto_x = st.margin_left_auto && st.margin_right_auto;
                Some(true)
            } else if let Some(v) = ctx.px_w(st, low) {
                st.margin_left_auto = false;
                st.margin_auto_x = false;
                st.margin[3] = v;
                Some(true)
            } else {
                Some(false)
            }
        }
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
            Some(true)
        }
        "padding-top" | "padding-bottom" => {
            let idx = if k == "padding-top" { 0 } else { 2 };
            let Some(v) = ctx.px_h_or_100(st, low) else {
                return Some(false);
            };
            st.padding[idx] = v;
            Some(true)
        }
        "padding-right" | "padding-left" => {
            let idx = if k == "padding-right" { 1 } else { 3 };
            let Some(v) = ctx.px_w(st, low) else {
                return Some(false);
            };
            st.padding[idx] = v;
            Some(true)
        }
        "padding-inline" => {
            let Some(v) = ctx.px_w(st, low) else {
                return Some(false);
            };
            st.padding[1] = v;
            st.padding[3] = v;
            Some(true)
        }
        "padding-block" => {
            let Some(v) = ctx.px_h_or_100(st, low) else {
                return Some(false);
            };
            st.padding[0] = v;
            st.padding[2] = v;
            Some(true)
        }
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
                Some(true)
            } else if let Some(h) = ctx.px_h(st, low) {
                st.height = Some(h);
                Some(true)
            } else if eval_length_px(low, 100, st.font_size, ctx.env).is_some() {
                st.height = None;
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
                Some(true)
            } else if let Some(h) = ctx.px_h(st, low) {
                st.min_height = Some(h);
                Some(true)
            } else if eval_length_px(low, 100, st.font_size, ctx.env).is_some() {
                st.min_height = None;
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
}
