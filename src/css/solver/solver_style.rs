//! Direct 1:1 algebraic CSS length & sizing IR (`Dim` + `SolverStyle`) projected from `StyleV2`.

use crate::css_cascade::{BoxSizingV2, StyleV2};

use super::types::{apply_aspect_ratio, box_adjust, Size};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LinearCalc {
    pub offset: f32,
    pub ratio: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Dim {
    Auto,
    Px(f32),
    Pct(f32),
    Calc(LinearCalc),
    FitContent,
}

impl Dim {
    #[inline]
    pub const fn is_auto(self) -> bool {
        matches!(self, Self::Auto)
    }

    #[inline]
    pub const fn is_pct_or_calc(self) -> bool {
        matches!(self, Self::Pct(_) | Self::Calc(_))
    }

    #[inline]
    pub fn resolve(self, basis: Option<f32>) -> Option<f32> {
        match self {
            Self::Auto | Self::FitContent => None,
            Self::Px(v) => Some(v),
            Self::Pct(p) => basis.map(|b| b * p / 100.0),
            Self::Calc(c) => basis.map(|b| c.offset + c.ratio * b),
        }
    }

    #[inline]
    pub fn resolve_non_neg(self, basis: Option<f32>) -> Option<f32> {
        self.resolve(basis).map(|v| v.max(0.0))
    }

    #[inline]
    pub fn resolve_box(self, basis: Option<f32>, box_sizing: BoxSizingV2, pb: f32) -> Option<f32> {
        box_adjust(self.resolve_non_neg(basis), box_sizing, pb)
    }

    #[inline]
    fn from_u32_pct_calc(px: Option<u32>, pct: Option<f32>, calc: Option<(f32, f32)>) -> Self {
        if let Some((offset, ratio)) = calc {
            Self::Calc(LinearCalc { offset, ratio })
        } else if let Some(p) = pct {
            Self::Pct(p)
        } else if let Some(v) = px {
            Self::Px(v as f32)
        } else {
            Self::Auto
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct SolverStyle {
    pub box_sizing: BoxSizingV2,
    pub size: Size<Dim>,
    pub min_size: Size<Dim>,
    pub max_size: Size<Dim>,
    pub flex_basis: Dim,
    pub aspect_ratio_pair: Option<(u32, u32)>,
}

impl SolverStyle {
    pub fn from_v2(st: &StyleV2) -> Self {
        let width = if st.fit_content {
            Dim::FitContent
        } else {
            Dim::from_u32_pct_calc(st.width, st.width_pct, st.width_calc)
        };
        let height = Dim::from_u32_pct_calc(st.height, st.height_pct, st.height_calc);
        let min_width = Dim::from_u32_pct_calc(st.min_width, st.min_width_pct, None);
        let max_width = Dim::from_u32_pct_calc(st.max_width, st.max_width_pct, None);
        let min_height = Dim::from_u32_pct_calc(st.min_height, st.min_height_pct, None);
        let max_height = Dim::from_u32_pct_calc(st.max_height, st.max_height_pct, None);
        let flex_basis =
            Dim::from_u32_pct_calc(st.flex_basis, st.flex_basis_pct, st.flex_basis_calc);
        Self {
            box_sizing: st.box_sizing,
            size: Size { width, height },
            min_size: Size { width: min_width, height: min_height },
            max_size: Size { width: max_width, height: max_height },
            flex_basis,
            aspect_ratio_pair: st.aspect_ratio,
        }
    }

    #[inline]
    pub fn resolve_dims(
        &self,
        parent_size: Size<Option<f32>>,
        pb: Size<f32>,
    ) -> (Size<Option<f32>>, Size<Option<f32>>, Size<Option<f32>>) {
        let sz = Size {
            width: self.size.width.resolve_box(parent_size.width, self.box_sizing, pb.width),
            height: self.size.height.resolve_box(parent_size.height, self.box_sizing, pb.height),
        };
        let min_sz = Size {
            width: self.min_size.width.resolve_box(parent_size.width, self.box_sizing, pb.width),
            height: self.min_size.height.resolve_box(parent_size.height, self.box_sizing, pb.height),
        };
        let max_sz = Size {
            width: self.max_size.width.resolve_box(parent_size.width, self.box_sizing, pb.width),
            height: self.max_size.height.resolve_box(parent_size.height, self.box_sizing, pb.height),
        };
        (sz, min_sz, max_sz)
    }

    #[inline]
    pub fn apply_ar(&self, sz: Size<Option<f32>>, pb: Size<f32>) -> Size<Option<f32>> {
        apply_aspect_ratio(sz, self.aspect_ratio_pair, self.box_sizing, pb)
    }
}
