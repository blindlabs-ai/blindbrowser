//! CSS 2.1 float shelf geometry, BFC containment, and unified inline/pre text cursor.

use crate::css_cascade::{ClearV2, DisplayV2, FloatV2, StyleV2, TextAlign};
use crate::css_measure::collect_composed_children;
use crate::css_text::{
    measure_text_single_line_fast, space_width_px, text_width_px_styled, wrap_text_lines_v2,
};
use crate::html_dom::{Document, NodeId, NodeKind};

#[derive(Clone, Copy, Debug)]
pub(crate) struct FloatRect {
    pub(crate) side: FloatV2,
    pub(crate) x: u32,
    pub(crate) y: u32,
    pub(crate) w: u32,
    pub(crate) bottom: u32,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct FloatShelf {
    pub(crate) items: Vec<FloatRect>,
    pub(crate) last_float_y: u32,
}

impl FloatShelf {
    pub(crate) fn new() -> Self {
        Self { items: Vec::new(), last_float_y: 0 }
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    pub(crate) fn clear_y(&self, clear: ClearV2) -> u32 {
        match clear {
            ClearV2::None => 0,
            ClearV2::Left => self
                .items
                .iter()
                .filter(|f| f.side == FloatV2::Left)
                .map(|f| f.bottom)
                .max()
                .unwrap_or(0),
            ClearV2::Right => self
                .items
                .iter()
                .filter(|f| f.side == FloatV2::Right)
                .map(|f| f.bottom)
                .max()
                .unwrap_or(0),
            ClearV2::Both => self.items.iter().map(|f| f.bottom).max().unwrap_or(0),
        }
    }

    pub(crate) fn max_bottom(&self) -> u32 {
        self.items.iter().map(|f| f.bottom).max().unwrap_or(0)
    }

    pub(crate) fn band_at(&self, y: u32, min_x: u32, max_x: u32) -> (u32, u32) {
        let (mut lx, mut rx) = (min_x, max_x);
        for f in &self.items {
            if f.y <= y && y < f.bottom && f.w > 0 {
                if f.side == FloatV2::Left {
                    lx = lx.max(f.x.saturating_add(f.w));
                } else if f.side == FloatV2::Right {
                    rx = rx.min(f.x);
                }
            }
        }
        if rx < lx { (lx, lx) } else { (lx, rx) }
    }

    pub(crate) fn place_float(
        &self,
        side: FloatV2,
        start_y: u32,
        min_x: u32,
        max_x: u32,
        w: u32,
    ) -> (u32, u32) {
        let mut y = start_y.max(self.last_float_y);
        for _ in 0..=self.items.len() {
            let (lx, rx) = self.band_at(y, min_x, max_x);
            let avail = rx.saturating_sub(lx);
            if w <= avail || (lx == min_x && rx == max_x) {
                let fx = if side == FloatV2::Right {
                    rx.saturating_sub(w).max(min_x)
                } else {
                    lx
                };
                return (fx, y);
            }
            let next_y = self
                .items
                .iter()
                .filter(|f| f.y <= y && f.bottom > y)
                .map(|f| f.bottom)
                .min();
            let Some(ny) = next_y else {
                let fx = if side == FloatV2::Right {
                    max_x.saturating_sub(w).max(min_x)
                } else {
                    min_x
                };
                return (fx, y);
            };
            y = ny;
        }
        (min_x, y)
    }

    pub(crate) fn push(&mut self, rect: FloatRect) {
        self.last_float_y = self.last_float_y.max(rect.y);
        self.items.push(rect);
    }

    pub(crate) fn translate_from_parent(&self, dx: i32, dy: i32) -> Self {
        let mut out = Self::new();
        let dx64 = dx as i64;
        let dy64 = dy as i64;
        for f in &self.items {
            let fy = f.y as i64 - dy64;
            let fb = f.bottom as i64 - dy64;
            if fb <= 0 {
                continue;
            }
            let fx = f.x as i64 - dx64;
            let fr = fx + f.w as i64;
            let (nx, nw) = if fx < 0 {
                if fr <= 0 && f.side == FloatV2::Left {
                    continue;
                }
                (0u32, fr.max(0) as u32)
            } else {
                (fx as u32, f.w)
            };
            let ny = fy.max(0) as u32;
            let nb = fb as u32;
            if nb > ny {
                out.push(FloatRect { side: f.side, x: nx, y: ny, w: nw, bottom: nb });
            }
        }
        out
    }

    pub(crate) fn export_since(&self, start_len: usize, dx: i32, dy: i32) -> Vec<FloatRect> {
        let mut out = Vec::new();
        let dx64 = dx as i64;
        let dy64 = dy as i64;
        for f in self.items.iter().skip(start_len) {
            let ny = (f.y as i64 + dy64).max(0) as u32;
            let nb = (f.bottom as i64 + dy64).max(0) as u32;
            if nb <= ny {
                continue;
            }
            let nx = (f.x as i64 + dx64).max(0) as u32;
            out.push(FloatRect { side: f.side, x: nx, y: ny, w: f.w, bottom: nb });
        }
        out
    }

    pub(crate) fn merge_shifted(&mut self, rects: &[FloatRect], dx: i32, dy: i32) {
        let dx64 = dx as i64;
        let dy64 = dy as i64;
        for f in rects {
            let ny = (f.y as i64 + dy64).max(0) as u32;
            let nb = (f.bottom as i64 + dy64).max(0) as u32;
            if nb <= ny {
                continue;
            }
            let nx = (f.x as i64 + dx64).max(0) as u32;
            self.push(FloatRect { side: f.side, x: nx, y: ny, w: f.w, bottom: nb });
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct IfcState {
    pub(crate) cy: u32,
    pub(crate) ix: u32,
    pub(crate) lh: u32,
    pub(crate) max_x: u32,
    pub(crate) pending_space: bool,
}

#[inline]
fn align_band_x(band_left: u32, band_right: u32, lw: u32, text_align: TextAlign) -> u32 {
    let bw = band_right.saturating_sub(band_left);
    match text_align {
        TextAlign::Center => band_left.saturating_add(bw.saturating_sub(lw) / 2),
        TextAlign::Right => band_left.saturating_add(bw.saturating_sub(lw)),
        TextAlign::Left => band_left,
    }
}

fn emit_pre_run(
    text: &str,
    tx_base: u32,
    y: u32,
    band_right: u32,
    st: &StyleV2,
    on_run: &mut impl FnMut(String, u32, u32, u32),
) {
    let trimmed = text.trim_start_matches(' ');
    if trimmed.is_empty() {
        return;
    }
    let lead = text.len().saturating_sub(trimmed.len());
    let lead_w = if lead > 0 {
        text_width_px_styled(&text[..lead], st.font_size, st.font_bold, st.font_mono)
    } else {
        0
    };
    let tx = tx_base.saturating_add(lead_w);
    on_run(trimmed.to_string(), tx, y, band_right.saturating_sub(tx));
}

fn step_pre_text_ifc(
    t: &str,
    st: &StyleV2,
    min_x: u32,
    max_x: u32,
    origin_y: u32,
    shelf: &FloatShelf,
    cur: &mut IfcState,
    next_inline_on_line: bool,
    mut on_run: impl FnMut(String, u32, u32, u32),
) {
    cur.pending_space = false;
    let segs: Vec<&str> = t.split('\n').collect();
    let last_idx = segs.len().saturating_sub(1);
    for (seg_idx, raw_seg) in segs.iter().enumerate() {
        let seg = raw_seg.trim_end_matches('\r');
        let (mut band_left, mut band_right) = shelf.band_at(cur.cy, min_x, max_x);
        if seg_idx > 0 {
            if cur.lh > 0 || cur.ix > band_left {
                cur.cy = cur.cy.saturating_add(cur.lh.max(st.line_height));
                let (nl, nr) = shelf.band_at(cur.cy, min_x, max_x);
                cur.ix = nl;
                cur.lh = 0;
                band_left = nl;
                band_right = nr;
            } else if cur.cy > origin_y
                && (!seg.is_empty() || seg_idx < last_idx || next_inline_on_line)
            {
                cur.cy = cur.cy.saturating_add(st.line_height);
                let (nl, nr) = shelf.band_at(cur.cy, min_x, max_x);
                cur.ix = nl;
                band_left = nl;
                band_right = nr;
            }
        }
        if seg.is_empty() {
            continue;
        }
        if cur.ix < band_left {
            cur.ix = band_left;
        }
        let seg_w = text_width_px_styled(seg, st.font_size, st.font_bold, st.font_mono);
        let rem_w = band_right.saturating_sub(cur.ix);
        if st.nowrap || seg_w <= rem_w {
            let is_last = seg_idx == last_idx && !next_inline_on_line;
            let tx = if cur.ix == band_left && is_last {
                align_band_x(band_left, band_right, seg_w, st.text_align)
            } else {
                cur.ix
            };
            emit_pre_run(seg, tx, cur.cy, band_right, st, &mut on_run);
            cur.ix = cur.ix.saturating_add(seg_w);
            cur.lh = cur.lh.max(st.line_height);
            cur.max_x = cur.max_x.max(cur.ix);
            continue;
        }
        if cur.ix > band_left && seg_w <= band_right.saturating_sub(band_left) {
            cur.cy = cur.cy.saturating_add(cur.lh.max(st.line_height));
            let (nl, nr) = shelf.band_at(cur.cy, min_x, max_x);
            cur.ix = nl;
            cur.lh = 0;
            band_left = nl;
            band_right = nr;
        }
        let wrap_w = band_right.saturating_sub(cur.ix).max(st.font_size.max(8));
        let wrapped = wrap_text_lines_v2(
            seg, st.font_size, st.font_bold, wrap_w, true, false, st.font_mono,
        );
        let w_last = wrapped.len().saturating_sub(1);
        for (wi, wline) in wrapped.into_iter().enumerate() {
            if wi > 0 {
                cur.cy = cur.cy.saturating_add(cur.lh.max(st.line_height));
                let (nl, nr) = shelf.band_at(cur.cy, min_x, max_x);
                cur.ix = nl;
                cur.lh = 0;
                band_left = nl;
                band_right = nr;
            }
            let lw = text_width_px_styled(&wline, st.font_size, st.font_bold, st.font_mono);
            let align_ok = cur.ix == band_left
                && (wi < w_last || seg_idx < last_idx || !next_inline_on_line);
            let tx = if align_ok {
                align_band_x(band_left, band_right, lw, st.text_align)
            } else {
                cur.ix
            };
            emit_pre_run(&wline, tx, cur.cy, band_right, st, &mut on_run);
            cur.ix = cur.ix.saturating_add(lw);
            cur.lh = cur.lh.max(st.line_height);
            cur.max_x = cur.max_x.max(cur.ix);
        }
    }
    cur.pending_space = false;
}

pub(crate) fn step_text_ifc(
    t: &str,
    st: &StyleV2,
    min_x: u32,
    max_x: u32,
    origin_y: u32,
    shelf: &FloatShelf,
    cur: &mut IfcState,
    next_inline_on_line: bool,
    mut on_run: impl FnMut(String, u32, u32, u32),
) {
    if t.is_empty() {
        return;
    }
    if st.preserve_newlines {
        step_pre_text_ifc(t, st, min_x, max_x, origin_y, shelf, cur, next_inline_on_line, on_run);
        return;
    }
    let sp = space_width_px(st.font_size, st.font_bold, st.font_mono);
    let (mut band_left, mut band_right) = shelf.band_at(cur.cy, min_x, max_x);
    if cur.ix < band_left {
        cur.ix = band_left;
    }
    if !st.nowrap {
        let need_sp = if cur.pending_space && cur.ix > band_left { sp } else { 0 };
        let rem_w = band_right.saturating_sub(cur.ix).saturating_sub(need_sp);
        if rem_w >= st.font_size.max(8) {
            if let Some((w, 1)) = measure_text_single_line_fast(
                t, st.font_size, st.font_bold, rem_w, false, false, st.font_mono,
            ) {
                cur.ix = cur.ix.saturating_add(need_sp);
                let tx = if cur.ix == band_left && !next_inline_on_line {
                    align_band_x(band_left, band_right, w, st.text_align)
                } else {
                    cur.ix
                };
                on_run(t.to_string(), tx, cur.cy, band_right.saturating_sub(tx));
                cur.ix = cur.ix.saturating_add(w);
                cur.lh = cur.lh.max(st.line_height);
                cur.max_x = cur.max_x.max(cur.ix);
                cur.pending_space = false;
                return;
            }
        }
    }
    let has_lead_ws = t.chars().next().is_some_and(char::is_whitespace);
    let has_trail_ws = t.chars().last().is_some_and(char::is_whitespace);
    if has_lead_ws && cur.ix > band_left {
        cur.pending_space = true;
    }
    let mut cur_line = String::new();
    let mut line_x = cur.ix;
    let mut line_w = 0u32;
    let mut had_word = false;
    for word in t.split_whitespace() {
        had_word = true;
        let ww = text_width_px_styled(word, st.font_size, st.font_bold, st.font_mono);
        let sp_w = if cur.pending_space && cur.ix > band_left { sp } else { 0 };
        if !st.nowrap
            && cur.ix > band_left
            && cur.ix.saturating_add(sp_w).saturating_add(ww) > band_right
        {
            if !cur_line.is_empty() {
                let tx = if line_x == band_left {
                    align_band_x(band_left, band_right, line_w, st.text_align)
                } else {
                    line_x
                };
                on_run(core::mem::take(&mut cur_line), tx, cur.cy, band_right.saturating_sub(tx));
                line_w = 0;
            }
            cur.cy = cur.cy.saturating_add(cur.lh);
            let (nl, nr) = shelf.band_at(cur.cy, min_x, max_x);
            band_left = nl;
            band_right = nr;
            cur.ix = band_left;
            cur.lh = 0;
            cur.pending_space = false;
        }
        if cur_line.is_empty() {
            let sp_add = if cur.pending_space && cur.ix > band_left { sp } else { 0 };
            cur.ix = cur.ix.saturating_add(sp_add);
            line_x = cur.ix;
            cur_line.push_str(word);
            line_w = ww;
            cur.ix = cur.ix.saturating_add(ww);
        } else {
            cur_line.push(' ');
            cur_line.push_str(word);
            line_w = line_w.saturating_add(sp).saturating_add(ww);
            cur.ix = cur.ix.saturating_add(sp).saturating_add(ww);
        }
        cur.lh = cur.lh.max(st.line_height);
        cur.max_x = cur.max_x.max(cur.ix);
        cur.pending_space = true;
    }
    if !cur_line.is_empty() {
        let tx = if line_x == band_left && !next_inline_on_line {
            align_band_x(band_left, band_right, line_w, st.text_align)
        } else {
            line_x
        };
        on_run(cur_line, tx, cur.cy, band_right.saturating_sub(tx));
    }
    if had_word {
        cur.pending_space = has_trail_ws;
    }
}

pub(crate) fn inline_ends_with_collapsible_ws(
    doc: &Document,
    styles: &[StyleV2],
    cid: NodeId,
) -> bool {
    let Some(root_st) = styles.get(cid) else {
        return false;
    };
    if root_st.display != DisplayV2::Inline || root_st.inline_flex || root_st.preserve_newlines {
        return false;
    }
    let mut stack = vec![(cid, 0usize)];
    while let Some((nid, depth)) = stack.pop() {
        if depth > 48 {
            continue;
        }
        let Some(node) = doc.node(nid) else {
            continue;
        };
        match &node.kind {
            NodeKind::Text(t) if !t.is_empty() => {
                return t.chars().last().is_some_and(char::is_whitespace);
            }
            NodeKind::Text(_) | NodeKind::Comment(_) => {}
            NodeKind::Element(_) | NodeKind::Document => {
                if nid != cid {
                    let Some(st) = styles.get(nid) else {
                        continue;
                    };
                    if st.display == DisplayV2::None {
                        continue;
                    }
                    if st.display != DisplayV2::Inline
                        || st.inline_flex
                        || st.preserve_newlines
                    {
                        return false;
                    }
                }
                for child in collect_composed_children(doc, styles, nid) {
                    stack.push((child, depth.saturating_add(1)));
                }
            }
        }
    }
    false
}
