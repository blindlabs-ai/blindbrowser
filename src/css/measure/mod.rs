//! Intrinsic box measurement, grid track resolution, and style tree builder.

mod box_model;
mod grid;
mod shadow;
mod types;

pub use crate::css_text::{
    char_advance_v2, text_width_px, wrap_text_lines, wrap_text_lines_pre, wrap_text_lines_styled,
};

pub(crate) use box_model::{
    apply_table_colspan_widths, cell_colspan, collect_row_cells, collect_table_rows,
    distribute_weighted_slack, measure_min_content_w, measure_v2, measure_v2_ex,
    run_iterative_measure,
};
pub use grid::{resolve_grid_tracks, resolve_grid_tracks_into};
pub(crate) use grid::{
    place_grid_items, resolve_grid_row_heights_into, resolve_grid_tracks_intrinsic_into,
    span_track_width,
};
pub use shadow::{collect_composed_children, compute_box_styles, compute_box_styles_with_rules};
pub(crate) use shadow::parse_doc_rules_and_index;
