//! CSS3 V2 property declaration application helper and CSS.supports SSOT.

mod flex_grid;
mod layout_props;
mod types;
mod visual_text;

use crate::css_cascade::StyleV2;
use crate::css_selectors::MediaEnv;

use flex_grid::apply_flex_grid_prop;
use layout_props::apply_layout_prop;
use types::ApplyCtx;
use visual_text::apply_visual_text_prop;

pub(crate) fn apply_decl_v2(
    st: &mut StyleV2,
    k: &str,
    raw: &str,
    pw: u32,
    ph_opt: Option<u32>,
    parent_fs: u32,
    parent_vis_hidden: bool,
    env: &MediaEnv,
) {
    let ctx = ApplyCtx {
        pw,
        ph_opt,
        parent_fs,
        parent_vis_hidden,
        env,
    };
    let _ = apply_decl_v2_checked(st, k, raw, &ctx);
}

pub fn css_supports_declaration(prop: &str, val: &str) -> bool {
    let p_trim = prop.trim();
    if p_trim.is_empty() || p_trim.bytes().any(|b| b.is_ascii_whitespace()) {
        return false;
    }
    let mut v_trim = val.trim();
    let tail_start = v_trim.len().saturating_sub(10);
    if v_trim.len() >= 10
        && v_trim.get(tail_start..).is_some_and(|s| s.eq_ignore_ascii_case("!important"))
    {
        v_trim = v_trim.get(..tail_start).unwrap_or("").trim();
    }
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
        pw: 1280,
        ph_opt: Some(720),
        parent_fs: 16,
        parent_vis_hidden: false,
        env: &env,
    };
    apply_decl_v2_checked(&mut st, &key, v_trim, &ctx)
}

fn apply_decl_v2_checked(st: &mut StyleV2, k: &str, raw: &str, ctx: &ApplyCtx<'_>) -> bool {
    let low = raw.trim().to_ascii_lowercase();
    if low.is_empty() {
        return false;
    }
    apply_layout_prop(st, k, &low, ctx)
        .or_else(|| apply_flex_grid_prop(st, k, &low, raw, ctx))
        .or_else(|| apply_visual_text_prop(st, k, &low, ctx))
        .unwrap_or(false)
}
