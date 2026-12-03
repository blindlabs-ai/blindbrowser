//! Shared CSS rule and declaration types.

use crate::css_selectors::Specificity;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CssDeclV2 {
    pub prop: String,
    pub val: String,
    pub important: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CssRuleV2 {
    pub selector: String,
    pub specificity: Specificity,
    pub layer: u32,
    pub decls: Vec<CssDeclV2>,
}
