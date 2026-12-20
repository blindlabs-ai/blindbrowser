//! Shared types for intrinsic measurement, grid resolution, and shadow style walks.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;

use crate::css_cascade::{CssRuleV2, MediaEnv, RuleIndex, StyleV2};
use crate::html_dom::{Document, NodeId};

pub(crate) const GRID_INF_LIMIT: u32 = u32::MAX / 2;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AvailableSpace {
    Definite(u32),
    MinContent,
    MaxContent,
}

pub(crate) struct CachedScopeRules {
    pub(crate) sr_rules: Vec<CssRuleV2>,
    pub(crate) host_rules: Vec<CssRuleV2>,
    pub(crate) slotted_rules: Vec<CssRuleV2>,
    pub(crate) sr_index: Option<RuleIndex>,
}

pub(crate) struct StyleWalk<'a> {
    pub(crate) doc: &'a Document,
    pub(crate) env: MediaEnv,
    pub(crate) out: &'a mut [StyleV2],
    pub(crate) slot_parents: BTreeMap<NodeId, (StyleV2, (u32, Option<u32>), Option<u32>)>,
    pub(crate) cand_scratch: Vec<usize>,
    pub(crate) scoped_owners: HashSet<NodeId>,
    pub(crate) scope_cache: HashMap<String, Arc<CachedScopeRules>>,
}
