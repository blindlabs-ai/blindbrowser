//! Shared types for intrinsic measurement, grid placement, and shadow style walks.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;

use crate::css_cascade::{CssRuleV2, MediaEnv, RuleIndex, StyleV2};
use crate::css::float_shelf::FloatShelf;
use crate::html_dom::{Document, NodeId};

pub(crate) const GRID_INF_LIMIT: u32 = u32::MAX / 2;

#[derive(Clone, Copy, Debug)]
pub(crate) struct PlacedGridItem {
    pub(crate) cid: NodeId,
    pub(crate) row: usize,
    pub(crate) row_span: usize,
    pub(crate) col: usize,
    pub(crate) col_span: usize,
}

pub(crate) struct GridPlacement {
    pub(crate) cols: usize,
    pub(crate) rows: usize,
    pub(crate) items: Vec<PlacedGridItem>,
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

pub(crate) enum MeasureMode {
    Grid {
        tracks: Vec<u32>,
        placement: GridPlacement,
        item_heights: Vec<u32>,
        col_gap: u32,
    },
    Table {
        rows: Vec<NodeId>,
        row_idx: usize,
        cells: Vec<NodeId>,
        cell_idx: usize,
        col_idx: usize,
        col_w: Vec<u32>,
        spans: Vec<(usize, usize, u32)>,
        rh: u32,
    },
    FlexRow {
        lw: u32,
        lh: u32,
        flex_wrap: bool,
        col_gap: u32,
        row_gap: u32,
    },
    BlockCol {
        is_col_flex: bool,
        is_bfc: bool,
        kid_shrink: bool,
        vis: u32,
        row_gap: u32,
        ix: u32,
        lh: u32,
        pending_space: bool,
        shelf: FloatShelf,
    },
}

pub(crate) struct MeasureFrame {
    pub(crate) id: NodeId,
    pub(crate) aw: u32,
    pub(crate) d: usize,
    pub(crate) bw: u32,
    pub(crate) hp: u32,
    pub(crate) vp: u32,
    pub(crate) iw: u32,
    pub(crate) kids: Vec<NodeId>,
    pub(crate) kid_idx: usize,
    pub(crate) cw: u32,
    pub(crate) ch: u32,
    pub(crate) mode: MeasureMode,
}
