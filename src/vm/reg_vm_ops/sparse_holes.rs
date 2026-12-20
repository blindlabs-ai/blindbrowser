use crate::html_dom::Document;
use crate::nanbox::JsWord;
use crate::reg_vm::RegVm;
use crate::zero_js_ast::JsTrap;

/// Sorted, disjoint half-open intervals `[start, end)` of elided/deleted array indices.
#[derive(Clone, Debug, Default)]
pub(crate) struct SparseHoles {
    ranges: Vec<(usize, usize)>,
}

impl SparseHoles {
    #[inline]
    pub(crate) fn is_empty(&self) -> bool {
        self.ranges.is_empty()
    }

    #[inline]
    pub(crate) fn contains(&self, idx: usize) -> bool {
        let p = self.ranges.partition_point(|&(s, _)| s <= idx);
        p > 0 && idx < self.ranges[p - 1].1
    }

    pub(crate) fn add_range(&mut self, start: usize, end: usize) {
        if start >= end {
            return;
        }
        let mut out = Vec::with_capacity(self.ranges.len().saturating_add(1));
        let mut cur_s = start;
        let mut cur_e = end;
        let mut inserted = false;
        for &(s, e) in &self.ranges {
            if e < cur_s {
                out.push((s, e));
            } else if cur_e < s {
                if !inserted {
                    out.push((cur_s, cur_e));
                    inserted = true;
                }
                out.push((s, e));
            } else {
                cur_s = cur_s.min(s);
                cur_e = cur_e.max(e);
            }
        }
        if !inserted {
            out.push((cur_s, cur_e));
        }
        self.ranges = out;
    }

    pub(crate) fn clear_range(&mut self, start: usize, end: usize) {
        if start >= end || self.ranges.is_empty() {
            return;
        }
        let mut out = Vec::with_capacity(self.ranges.len().saturating_add(1));
        for &(s, e) in &self.ranges {
            if e <= start || s >= end {
                out.push((s, e));
            } else {
                if s < start {
                    out.push((s, start));
                }
                if e > end {
                    out.push((end, e));
                }
            }
        }
        self.ranges = out;
    }

    pub(crate) fn truncate(&mut self, new_len: usize) {
        if self.ranges.is_empty() {
            return;
        }
        self.ranges.retain_mut(|(s, e)| {
            if *s >= new_len {
                false
            } else {
                if *e > new_len {
                    *e = new_len;
                }
                *s < *e
            }
        });
    }

    pub(crate) fn splice(&mut self, start: usize, del_count: usize, ins_count: usize) {
        if self.ranges.is_empty() || (del_count == 0 && ins_count == 0) {
            return;
        }
        let del_end = start.saturating_add(del_count);
        let mut next = Self::default();
        for &(s, e) in &self.ranges {
            if s < start {
                next.add_range(s, e.min(start));
            }
            if e > del_end {
                let tail_s = s.max(del_end).saturating_sub(del_count).saturating_add(ins_count);
                let tail_e = e.saturating_sub(del_count).saturating_add(ins_count);
                next.add_range(tail_s, tail_e);
            }
        }
        self.ranges = next.ranges;
    }

    pub(crate) fn reverse(&mut self, len: usize) {
        if self.ranges.is_empty() {
            return;
        }
        let mut out = Vec::with_capacity(self.ranges.len());
        for &(s, e) in self.ranges.iter().rev() {
            if e <= len {
                out.push((len - e, len - s));
            }
        }
        self.ranges = out;
    }

    pub(crate) fn slice_range(&self, start: usize, end: usize) -> Self {
        let mut out = Self::default();
        if start >= end || self.ranges.is_empty() {
            return out;
        }
        for &(s, e) in &self.ranges {
            let cs = s.max(start);
            let ce = e.min(end);
            if cs < ce {
                out.add_range(cs - start, ce - start);
            }
        }
        out
    }

    pub(crate) fn copy_within(&mut self, from: usize, to: usize, count: usize) {
        if count == 0 || (self.ranges.is_empty()) {
            return;
        }
        let src_slice = self.slice_range(from, from.saturating_add(count));
        self.clear_range(to, to.saturating_add(count));
        for (s, e) in src_slice.ranges {
            self.add_range(to.saturating_add(s), to.saturating_add(e));
        }
    }

    pub(crate) fn append_shifted(&mut self, offset: usize, other: &Self) {
        for &(s, e) in &other.ranges {
            self.add_range(offset.saturating_add(s), offset.saturating_add(e));
        }
    }
}

impl RegVm {
    #[inline]
    pub(crate) fn is_array_hole(&self, aid: u32, idx: usize) -> bool {
        !self.array_holes.is_empty()
            && self.array_holes.get(&aid).is_some_and(|h| h.contains(idx))
    }

    #[inline]
    pub(crate) fn mark_array_hole(&mut self, aid: u32, idx: usize) {
        self.array_holes.entry(aid).or_default().add_range(idx, idx.saturating_add(1));
    }

    #[inline]
    pub(crate) fn mark_array_hole_range(&mut self, aid: u32, start: usize, end: usize) {
        if start < end {
            self.array_holes.entry(aid).or_default().add_range(start, end);
        }
    }

    #[inline]
    pub(crate) fn clear_array_hole(&mut self, aid: u32, idx: usize) {
        if !self.array_holes.is_empty() {
            if let Some(h) = self.array_holes.get_mut(&aid) {
                h.clear_range(idx, idx.saturating_add(1));
                if h.is_empty() {
                    self.array_holes.remove(&aid);
                }
            }
        }
    }

    #[inline]
    pub(crate) fn clear_array_hole_range(&mut self, aid: u32, start: usize, end: usize) {
        if !self.array_holes.is_empty() && start < end {
            if let Some(h) = self.array_holes.get_mut(&aid) {
                h.clear_range(start, end);
                if h.is_empty() {
                    self.array_holes.remove(&aid);
                }
            }
        }
    }

    #[inline]
    pub(crate) fn truncate_array_holes(&mut self, aid: u32, new_len: usize) {
        if !self.array_holes.is_empty() {
            if let Some(h) = self.array_holes.get_mut(&aid) {
                h.truncate(new_len);
                if h.is_empty() {
                    self.array_holes.remove(&aid);
                }
            }
        }
    }

    #[inline]
    pub(crate) fn splice_array_holes(&mut self, aid: u32, start: usize, del: usize, ins: usize) {
        if !self.array_holes.is_empty() {
            if let Some(h) = self.array_holes.get_mut(&aid) {
                h.splice(start, del, ins);
                if h.is_empty() {
                    self.array_holes.remove(&aid);
                }
            }
        }
    }

    #[inline]
    pub(crate) fn reverse_array_holes(&mut self, aid: u32, len: usize) {
        if !self.array_holes.is_empty() {
            if let Some(h) = self.array_holes.get_mut(&aid) {
                h.reverse(len);
            }
        }
    }

    #[inline]
    pub(crate) fn copy_within_array_holes(
        &mut self,
        aid: u32,
        from: usize,
        to: usize,
        count: usize,
    ) {
        if !self.array_holes.is_empty() {
            if let Some(h) = self.array_holes.get_mut(&aid) {
                h.copy_within(from, to, count);
                if h.is_empty() {
                    self.array_holes.remove(&aid);
                }
            }
        }
    }

    pub(crate) fn copy_sliced_holes(&mut self, src_aid: u32, dst_aid: u32, start: usize, end: usize) {
        if !self.array_holes.is_empty() {
            if let Some(src_h) = self.array_holes.get(&src_aid) {
                let sliced = src_h.slice_range(start, end);
                if !sliced.is_empty() {
                    self.array_holes.insert(dst_aid, sliced);
                }
            }
        }
    }

    pub(crate) fn append_array_holes(&mut self, dst_aid: u32, offset: usize, src_aid: u32) {
        if !self.array_holes.is_empty() {
            if let Some(src_h) = self.array_holes.get(&src_aid).cloned() {
                if !src_h.is_empty() {
                    self.array_holes.entry(dst_aid).or_default().append_shifted(offset, &src_h);
                }
            }
        }
    }

    pub(super) fn exec_array_hole(&mut self, reg_base: usize, reg_len: usize, a: usize) {
        let arr_w = self.get_r(reg_base, reg_len, a);
        if let Some(aid) = arr_w.as_arr_id() {
            if let Some(arr) = self.arrays.get_mut(aid as usize) {
                let idx = arr.len();
                arr.push(JsWord::UNDEFINED);
                self.mark_array_hole(aid, idx);
            }
        }
    }

    pub(super) fn exec_set_class_parent(&mut self, cls_w: JsWord, parent_w: JsWord) {
        if let Some(cid) = cls_w.as_class_id() {
            self.class_parents.insert(cid, parent_w);
            if self.is_user_class(cls_w).is_some() && parent_w != JsWord::UNDEFINED {
                if let Ok(Some(oid)) = self.ensure_callable_props_oid(cls_w) {
                    let proto_oid = parent_w
                        .as_obj_id()
                        .or_else(|| self.get_callable_props_oid(parent_w));
                    if let Some(o) = self.objects.get_mut(oid as usize) {
                        o.proto = proto_oid;
                    }
                    let _ = self.set_obj_prop_name(
                        JsWord::from_obj_id(oid),
                        crate::constants::vm_sentinels::SENTINEL_PROTO,
                        parent_w,
                    );
                }
            }
        }
    }

    pub(crate) fn close_iterator(
        &mut self,
        iter_w: JsWord,
        is_throw: bool,
        mut doc: Option<&mut Document>,
    ) -> Result<(), JsTrap> {
        if iter_w.as_obj_id().is_none() {
            return Ok(());
        }
        let res = (|| -> Result<(), JsTrap> {
            let ret_fn = self.get_prop_by_name_val(iter_w, "return", doc.as_deref_mut())?;
            if !ret_fn.is_nullish() {
                if !self.is_callable_word(ret_fn) {
                    return Err(JsTrap::TypeError(
                        "Iterator.return is not a function".to_string(),
                    ));
                }
                let res_obj = self.call_word(ret_fn, iter_w, &[], doc)?;
                if !is_throw && !Self::is_non_prim(res_obj) {
                    return Err(JsTrap::TypeError(
                        "Iterator result is not an object".to_string(),
                    ));
                }
            }
            Ok(())
        })();
        if is_throw {
            Ok(())
        } else {
            res
        }
    }

    pub(super) fn exec_iter_close(
        &mut self,
        iter_w: JsWord,
        kind_w: JsWord,
        reg_base: usize,
        open_base: usize,
        doc: Option<&mut Document>,
    ) -> Result<(), JsTrap> {
        let is_throw = kind_w.as_int() == Some(1);
        let has_open = open_base < self.frame_open_upvals.len();
        if has_open {
            self.flush_open_upvals_stack(reg_base, open_base);
        }
        let res = self.close_iterator(iter_w, is_throw, doc);
        if has_open {
            self.reload_open_upvals_stack(reg_base, open_base);
        }
        res
    }
}
