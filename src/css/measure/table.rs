//! CSS 2.1 Section 17.2.1 table-box collection and column width helpers.

use super::shadow::collect_composed_children;
use crate::css_cascade::{DisplayV2, PositionV2, StyleV2};
use crate::html_dom::{Document, NodeId, NodeKind};

#[derive(Clone, Debug)]
pub(crate) enum TableCellBox {
    Element(NodeId),
    Anon(Vec<NodeId>),
}

#[derive(Clone, Debug)]
pub(crate) struct TableRowBox {
    pub(crate) row_node: Option<NodeId>,
    pub(crate) cells: Vec<TableCellBox>,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct TableStructure {
    pub(crate) captions: Vec<NodeId>,
    pub(crate) rows: Vec<TableRowBox>,
    pub(crate) out_of_flow: Vec<NodeId>,
}

pub(crate) fn is_whitespace_text(doc: &Document, styles: &[StyleV2], cid: NodeId) -> bool {
    doc.node(cid).is_some_and(|n| {
        matches!(
            &n.kind,
            NodeKind::Text(t)
                if t.bytes().all(|b| matches!(b, b' ' | b'\t' | b'\n' | b'\r' | 0x0C))
        )
    }) && !styles.get(cid).is_some_and(|s| s.preserve_newlines)
}

fn is_table_cell(doc: &Document, styles: &[StyleV2], cid: NodeId) -> bool {
    doc.element(cid).is_some()
        && styles.get(cid).is_some_and(|s| s.display == DisplayV2::TableCell)
}

fn collect_cells_from_seq(
    doc: &Document,
    styles: &[StyleV2],
    seq: &[NodeId],
    out_of_flow: &mut Vec<NodeId>,
) -> Vec<TableCellBox> {
    let mut cells = Vec::new();
    let mut anon: Vec<NodeId> = Vec::new();
    let mut pending_ws: Option<NodeId> = None;
    for &cid in seq {
        let Some(node) = doc.node(cid) else { continue };
        if matches!(node.kind, NodeKind::Document | NodeKind::Comment(_)) {
            continue;
        }
        if let Some(st) = styles.get(cid) {
            if st.display == DisplayV2::None {
                continue;
            }
            if doc.element(cid).is_some()
                && matches!(st.position, PositionV2::Absolute | PositionV2::Fixed)
            {
                out_of_flow.push(cid);
                continue;
            }
            if doc.element(cid).is_some()
                && matches!(st.display, DisplayV2::TableColumnGroup | DisplayV2::TableColumn)
            {
                pending_ws = None;
                if !anon.is_empty() {
                    cells.push(TableCellBox::Anon(std::mem::take(&mut anon)));
                }
                continue;
            }
        }
        if is_table_cell(doc, styles, cid) {
            pending_ws = None;
            if !anon.is_empty() {
                cells.push(TableCellBox::Anon(std::mem::take(&mut anon)));
            }
            cells.push(TableCellBox::Element(cid));
        } else if is_whitespace_text(doc, styles, cid) {
            if !anon.is_empty() {
                pending_ws = Some(cid);
            }
        } else {
            if let Some(ws) = pending_ws.take() {
                anon.push(ws);
            }
            anon.push(cid);
        }
    }
    if !anon.is_empty() {
        cells.push(TableCellBox::Anon(anon));
    }
    cells
}

fn flush_anon_row(
    doc: &Document,
    styles: &[StyleV2],
    pending_row: &mut Vec<NodeId>,
    pending_ws: &mut Option<NodeId>,
    out_rows: &mut Vec<TableRowBox>,
    out_of_flow: &mut Vec<NodeId>,
) {
    *pending_ws = None;
    if pending_row.is_empty() {
        return;
    }
    let seq = std::mem::take(pending_row);
    let cells = collect_cells_from_seq(doc, styles, &seq, out_of_flow);
    if !cells.is_empty() {
        out_rows.push(TableRowBox { row_node: None, cells });
    }
}

fn collect_rows_from_seq(
    doc: &Document,
    styles: &[StyleV2],
    seq: &[NodeId],
    allow_groups: bool,
    out_of_flow: &mut Vec<NodeId>,
    captions: &mut Vec<NodeId>,
) -> (Vec<TableRowBox>, Vec<TableRowBox>, Vec<TableRowBox>) {
    let mut header_rows = Vec::new();
    let mut body_rows = Vec::new();
    let mut footer_rows = Vec::new();
    let mut pending_row: Vec<NodeId> = Vec::new();
    let mut pending_ws: Option<NodeId> = None;

    for &cid in seq {
        let Some(node) = doc.node(cid) else { continue };
        if matches!(node.kind, NodeKind::Document | NodeKind::Comment(_)) {
            continue;
        }
        let disp = styles.get(cid).map_or(DisplayV2::Block, |s| s.display);
        if disp == DisplayV2::None {
            continue;
        }
        if doc.element(cid).is_some()
            && styles
                .get(cid)
                .is_some_and(|s| matches!(s.position, PositionV2::Absolute | PositionV2::Fixed))
        {
            out_of_flow.push(cid);
            continue;
        }
        if doc.element(cid).is_some() {
            match disp {
                DisplayV2::TableColumnGroup | DisplayV2::TableColumn => {
                    flush_anon_row(
                        doc,
                        styles,
                        &mut pending_row,
                        &mut pending_ws,
                        &mut body_rows,
                        out_of_flow,
                    );
                    continue;
                }
                DisplayV2::TableCaption if allow_groups => {
                    flush_anon_row(
                        doc,
                        styles,
                        &mut pending_row,
                        &mut pending_ws,
                        &mut body_rows,
                        out_of_flow,
                    );
                    captions.push(cid);
                    continue;
                }
                DisplayV2::TableHeaderGroup
                | DisplayV2::TableRowGroup
                | DisplayV2::TableFooterGroup
                    if allow_groups =>
                {
                    flush_anon_row(
                        doc,
                        styles,
                        &mut pending_row,
                        &mut pending_ws,
                        &mut body_rows,
                        out_of_flow,
                    );
                    let gkids = collect_composed_children(doc, styles, cid);
                    let (_, grows, _) = collect_rows_from_seq(
                        doc,
                        styles,
                        &gkids,
                        false,
                        out_of_flow,
                        captions,
                    );
                    match disp {
                        DisplayV2::TableHeaderGroup => header_rows.extend(grows),
                        DisplayV2::TableFooterGroup => footer_rows.extend(grows),
                        _ => body_rows.extend(grows),
                    }
                    continue;
                }
                DisplayV2::TableRow => {
                    flush_anon_row(
                        doc,
                        styles,
                        &mut pending_row,
                        &mut pending_ws,
                        &mut body_rows,
                        out_of_flow,
                    );
                    let rkids = collect_composed_children(doc, styles, cid);
                    let cells = collect_cells_from_seq(doc, styles, &rkids, out_of_flow);
                    body_rows.push(TableRowBox { row_node: Some(cid), cells });
                    continue;
                }
                DisplayV2::TableCell => {
                    pending_ws = None;
                    pending_row.push(cid);
                    continue;
                }
                _ => {}
            }
        }
        if is_whitespace_text(doc, styles, cid) {
            if pending_row
                .last()
                .is_some_and(|&prev| !is_table_cell(doc, styles, prev))
            {
                pending_ws = Some(cid);
            }
        } else {
            if let Some(ws) = pending_ws.take() {
                pending_row.push(ws);
            }
            pending_row.push(cid);
        }
    }
    flush_anon_row(
        doc,
        styles,
        &mut pending_row,
        &mut pending_ws,
        &mut body_rows,
        out_of_flow,
    );
    (header_rows, body_rows, footer_rows)
}

pub(crate) fn collect_table_structure(
    doc: &Document,
    styles: &[StyleV2],
    tid: NodeId,
) -> TableStructure {
    let mut captions = Vec::new();
    let mut out_of_flow = Vec::new();
    let kids = collect_composed_children(doc, styles, tid);
    let (hdr, body, ftr) =
        collect_rows_from_seq(doc, styles, &kids, true, &mut out_of_flow, &mut captions);
    let mut rows = Vec::with_capacity(hdr.len() + body.len() + ftr.len());
    rows.extend(hdr);
    rows.extend(body);
    rows.extend(ftr);
    TableStructure { captions, rows, out_of_flow }
}

pub(crate) fn cell_colspan(doc: &Document, cell: NodeId) -> usize {
    doc.get_attr(cell, "colspan")
        .and_then(|s| s.trim().parse::<usize>().ok())
        .filter(|&n| n >= 1)
        .unwrap_or(1)
        .min(64)
}

pub(crate) fn cell_box_colspan(doc: &Document, cell: &TableCellBox) -> usize {
    match cell {
        TableCellBox::Element(cid) => cell_colspan(doc, *cid),
        TableCellBox::Anon(_) => 1,
    }
}
