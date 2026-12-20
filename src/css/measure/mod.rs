//! Intrinsic box measurement, grid track resolution, and style tree builder.

mod box_model;
mod grid;
mod shadow;
mod table;
mod types;

pub use crate::css_text::{
    char_advance_v2, text_width_px, wrap_text_lines, wrap_text_lines_pre, wrap_text_lines_styled,
};

pub(crate) use box_model::run_iterative_measure;
pub use types::AvailableSpace;
pub(crate) use table::{cell_box_colspan, collect_table_structure, TableCellBox};
pub use grid::{resolve_grid_tracks, resolve_grid_tracks_into};
pub use shadow::{collect_composed_children, compute_box_styles, compute_box_styles_with_rules};
pub(crate) use shadow::parse_doc_rules_and_index;
