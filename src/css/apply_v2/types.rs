//! Shared context and scalar length parsers for CSS property declaration application.

use crate::css_cascade::{DisplayV2, StyleV2};
use crate::css_layout::ColorRgba;
use crate::css_selectors::MediaEnv;
use crate::css_values::{eval_length_px, eval_length_px_opt};

pub(super) struct ApplyCtx<'a> {
    pub(super) tag: &'a str,
    pub(super) ua_display: DisplayV2,
    pub(super) pw: u32,
    pub(super) ph_opt: Option<u32>,
    pub(super) parent_fs: u32,
    pub(super) parent_display: DisplayV2,
    pub(super) parent_inline_flex: bool,
    pub(super) parent_vis_hidden: bool,
    pub(super) parent_color: ColorRgba,
    pub(super) parent_color_scheme: Option<bool>,
    pub(super) env: &'a MediaEnv,
}

impl<'a> ApplyCtx<'a> {
    pub(super) fn ph_fb(&self) -> u32 {
        self.ph_opt.unwrap_or(self.env.viewport_h)
    }

    pub(super) fn px_w(&self, st: &StyleV2, v: &str) -> Option<u32> {
        eval_length_px(v, self.pw, st.font_size, self.env).map(|n| n.max(0) as u32)
    }

    pub(super) fn px_h(&self, st: &StyleV2, v: &str) -> Option<u32> {
        eval_length_px_opt(v, self.ph_opt, st.font_size, self.env).map(|n| n.max(0) as u32)
    }

    pub(super) fn px_h_or_100(&self, st: &StyleV2, v: &str) -> Option<u32> {
        self.px_h(st, v)
            .or_else(|| eval_length_px(v, 100, st.font_size, self.env).map(|n| n.max(0) as u32))
    }
}

pub(super) fn parse_nonneg_f32(raw: &str) -> Option<f32> {
    raw.parse::<f32>().ok().filter(|v| v.is_finite() && *v >= 0.0)
}

pub(super) fn parse_pct_len(raw: &str) -> Option<f32> {
    raw.strip_suffix('%')
        .and_then(|n| n.trim().parse::<f32>().ok())
        .filter(|v| v.is_finite() && *v >= 0.0)
}
