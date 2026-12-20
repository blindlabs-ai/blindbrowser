//! `MutationObserver`, `ResizeObserver`, `IntersectionObserver`, and `PerformanceObserver`.

use crate::constants::webapi::{KEY_IO_INSTANCES, KEY_KIND, KEY_MO_INSTANCES, KEY_PO_INSTANCES, KEY_RO_INSTANCES};
use super::reg_webapi::{KEY_OBS_CB, KEY_OBS_DOC_ID, KEY_OBS_KIND, KEY_OBS_QUEUE, KEY_OBS_TARGETS};
use super::webapi_cssom::sync_dirty_css_styles;
use super::webapi_custom_elements::{flush_ce_reactions_opt, is_callable_word};
use super::webapi_events::get_obj_str_prop;
use super::webapi_fetch::ensure_global_arr_id;
use super::webapi_geom::make_dom_rect_obj;
use super::webapi_timers::performance_now_ms;
use crate::html_dom::Document;
use crate::nanbox::{HostBuiltin, JsWord};
use crate::reg_vm::RegVm;
use crate::zero_js_ast::JsTrap;

const KEY_OBS_SEQ: &str = "\x01obs_seq";
const KEY_OBS_UID: &str = "\x01obs_uid";
const KEY_OBS_THRESHOLDS: &str = "\x01obs_thresholds";

fn next_observer_uid(vm: &mut RegVm) -> u64 {
    let sym = vm.syms.intern(KEY_OBS_SEQ);
    let next = vm
        .globals
        .get(&sym)
        .and_then(|w| w.as_f64())
        .map_or(1u64, |v| (v as u64).saturating_add(1));
    vm.globals.insert(sym, JsWord::from_f64(next as f64));
    next
}

fn parse_io_thresholds(vm: &RegVm, init_oid: Option<u32>) -> Result<Vec<f64>, JsTrap> {
    let Some(oid) = init_oid else {
        return Ok(vec![0.0]);
    };
    let Some(tw) = vm.get_obj_prop_by_name(oid, "threshold").filter(|&w| w != JsWord::UNDEFINED) else {
        return Ok(vec![0.0]);
    };
    let mut vals = Vec::new();
    if let Some(aid) = tw.as_arr_id() {
        let items = vm.arrays.get(aid as usize).cloned().unwrap_or_default();
        for item in items {
            let v = vm.to_num(item);
            if !v.is_finite() || !(0.0..=1.0).contains(&v) {
                return Err(JsTrap::RuntimeError("RangeError: threshold must be in [0, 1]".to_string()));
            }
            vals.push(v);
        }
        if vals.is_empty() {
            vals.push(0.0);
        }
    } else {
        let v = vm.to_num(tw);
        if !v.is_finite() || !(0.0..=1.0).contains(&v) {
            return Err(JsTrap::RuntimeError("RangeError: threshold must be in [0, 1]".to_string()));
        }
        vals.push(v);
    }
    crate::util_sort::sort_stable_f64(&mut vals);
    vals.dedup_by(|a, b| (*a - *b).abs() <= 1e-9);
    Ok(vals)
}

fn parse_root_margin_token(tok: &str) -> (f64, bool) {
    let t = tok.trim();
    if let Some(num) = t.strip_suffix("px").or_else(|| t.strip_suffix("PX")) {
        return (num.trim().parse::<f64>().ok().filter(|v| v.is_finite()).unwrap_or(0.0), false);
    }
    if let Some(num) = t.strip_suffix('%') {
        return (num.trim().parse::<f64>().ok().filter(|v| v.is_finite()).unwrap_or(0.0), true);
    }
    (t.parse::<f64>().ok().filter(|v| v.is_finite()).unwrap_or(0.0), false)
}

fn parse_root_margin_4(raw: &str) -> [(f64, bool); 4] {
    let parts: Vec<(f64, bool)> = raw
        .split_ascii_whitespace()
        .filter(|s| !s.is_empty())
        .take(4)
        .map(parse_root_margin_token)
        .collect();
    match parts.as_slice() {
        [] => [(0.0, false); 4],
        [a] => [*a, *a, *a, *a],
        [v, h] => [*v, *h, *v, *h],
        [t, h, b] => [*t, *h, *b, *h],
        [t, r, b, l, ..] => [*t, *r, *b, *l],
    }
}

fn resolve_margin_px(m: (f64, bool), basis: f64) -> f64 {
    if m.1 { (m.0 * 0.01) * basis } else { m.0 }
}

fn threshold_bucket(is_isect: bool, ratio: f64, thresholds: &[f64]) -> i32 {
    if !is_isect {
        return -1;
    }
    let mut bucket = 0i32;
    for &t in thresholds {
        if ratio + 1e-9 >= t {
            bucket = bucket.saturating_add(1);
        }
    }
    bucket
}

pub(super) fn init_observer_kind(
    vm: &mut RegVm,
    inst: JsWord,
    args: &[JsWord],
    doc: Option<&mut Document>,
    obs_kind: &str,
) -> Result<JsWord, JsTrap> {
    let cb = args.first().copied().unwrap_or(JsWord::UNDEFINED);
    if !is_callable_word(cb) {
        return Err(JsTrap::TypeError(format!("{obs_kind} callback must be a function")));
    }
    let obs_uid = next_observer_uid(vm);
    let kw = vm.alloc_str("Observer".to_string());
    let okw = vm.alloc_str(obs_kind.to_string());
    let queue = vm.alloc_arr(Vec::new())?;
    let targets = vm.alloc_arr(Vec::new())?;
    for (k, v) in [
        (KEY_KIND, kw),
        (KEY_OBS_KIND, okw),
        (KEY_OBS_CB, cb),
        (KEY_OBS_QUEUE, queue),
        (KEY_OBS_TARGETS, targets),
        (KEY_OBS_UID, JsWord::from_f64(obs_uid as f64)),
    ] {
        vm.set_own_slot_name(inst, k, v)?;
    }
    let list_key = match obs_kind {
        "MutationObserver" => {
            let obs_id = vm.with_doc_mut(doc, |_vm, d| Ok(d.create_mutation_observer()))?;
            vm.set_own_slot_name(inst, KEY_OBS_DOC_ID, JsWord::from_int(obs_id as i32))?;
            KEY_MO_INSTANCES
        }
        "IntersectionObserver" => {
            let init_oid = args.get(1).and_then(|w| w.as_obj_id());
            let root = init_oid
                .and_then(|o| vm.get_obj_prop_by_name(o, "root"))
                .unwrap_or(JsWord::NULL);
            let rm_s = init_oid
                .and_then(|o| vm.get_obj_prop_by_name(o, "rootMargin"))
                .filter(|&w| !w.is_nullish())
                .map_or_else(|| "0px".to_string(), |w| vm.format_word(w));
            let thresholds = parse_io_thresholds(vm, init_oid)?;
            let th_words: Vec<JsWord> = thresholds.into_iter().map(JsWord::from_f64).collect();
            let th_arr = vm.alloc_arr(th_words)?;
            let rm = vm.alloc_str(rm_s);
            vm.set_own_slot_name(inst, "root", root)?;
            vm.set_own_slot_name(inst, "rootMargin", rm)?;
            vm.set_own_slot_name(inst, KEY_OBS_THRESHOLDS, th_arr)?;
            KEY_IO_INSTANCES
        }
        "PerformanceObserver" => KEY_PO_INSTANCES,
        _ => KEY_RO_INSTANCES,
    };
    let aid = ensure_global_arr_id(vm, list_key)?;
    if let Some(arr) = vm.arrays.get_mut(aid as usize) {
        arr.push(inst);
    }
    Ok(inst)
}

fn parse_mo_init(vm: &RegVm, init_word: Option<JsWord>) -> Result<crate::html_dom::dom_shadow::MutationObserverInit, JsTrap> {
    let Some(oid) = init_word.and_then(|w| w.as_obj_id()) else {
        return Err(JsTrap::TypeError("MutationObserver.observe requires options object".to_string()));
    };
    let bprop = |k: &str| -> Option<bool> {
        vm.get_obj_prop_by_name(oid, k)
            .filter(|&w| w != JsWord::UNDEFINED)
            .map(|w| vm.is_truthy(w))
    };
    let mut init = crate::html_dom::dom_shadow::MutationObserverInit {
        child_list: bprop("childList").unwrap_or(false),
        attributes: bprop("attributes").unwrap_or(false),
        character_data: bprop("characterData").unwrap_or(false),
        subtree: bprop("subtree").unwrap_or(false),
        attribute_old_value: bprop("attributeOldValue").unwrap_or(false),
        character_data_old_value: bprop("characterDataOldValue").unwrap_or(false),
        attribute_filter: Vec::new(),
    };
    if let Some(faid) = vm.get_obj_prop_by_name(oid, "attributeFilter").and_then(|w| w.as_arr_id()) {
        if let Some(items) = vm.arrays.get(faid as usize) {
            for &w in items {
                init.attribute_filter.push(vm.format_word(w).trim().to_ascii_lowercase());
            }
        }
        if bprop("attributes").is_none() {
            init.attributes = true;
        }
    }
    if init.attribute_old_value && bprop("attributes").is_none() {
        init.attributes = true;
    }
    if init.character_data_old_value && bprop("characterData").is_none() {
        init.character_data = true;
    }
    Ok(init)
}

fn mutation_record_to_js(vm: &mut RegVm, rec: &crate::html_dom::dom_shadow::MutationRecord) -> Result<JsWord, JsTrap> {
    let obj = vm.alloc_obj(None)?;
    let ty_w = vm.alloc_str(rec.record_type.clone());
    let added: Vec<JsWord> = rec.added_nodes.iter().map(|&n| JsWord::from_elem_id(n as u32)).collect();
    let removed: Vec<JsWord> = rec.removed_nodes.iter().map(|&n| JsWord::from_elem_id(n as u32)).collect();
    let added_w = vm.alloc_arr(added)?;
    let removed_w = vm.alloc_arr(removed)?;
    let attr_w = rec.attribute_name.as_ref().map_or(JsWord::NULL, |s| vm.alloc_str(s.clone()));
    let old_w = rec.old_value.as_ref().map_or(JsWord::NULL, |s| vm.alloc_str(s.clone()));
    for (k, v) in [
        ("type", ty_w),
        ("target", JsWord::from_elem_id(rec.target as u32)),
        ("addedNodes", added_w),
        ("removedNodes", removed_w),
        ("previousSibling", JsWord::NULL),
        ("nextSibling", JsWord::NULL),
        ("attributeName", attr_w),
        ("attributeNamespace", JsWord::NULL),
        ("oldValue", old_w),
    ] {
        vm.set_own_slot_name(obj, k, v)?;
    }
    Ok(obj)
}

pub(super) fn call_observer_method(
    vm: &mut RegVm,
    recv: JsWord,
    oid: u32,
    name: &str,
    args: &[JsWord],
    doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    let obs_kind = get_obj_str_prop(vm, oid, KEY_OBS_KIND).unwrap_or_default();
    match name {
        "observe" => {
            let target_w = args.first().copied().unwrap_or(JsWord::UNDEFINED);
            if obs_kind == "MutationObserver" {
                let init = parse_mo_init(vm, args.get(1).copied())?;
                let cur_id = vm
                    .get_obj_prop_by_name(oid, KEY_OBS_DOC_ID)
                    .and_then(|w| w.as_int())
                    .filter(|&id| id >= 0)
                    .map(|id| id as usize);
                let new_id = vm.with_doc_mut(doc, |_vm, d| {
                    let nid = if let Some(eid) = target_w.as_elem_id() {
                        eid as usize
                    } else if target_w.as_host() == Some(HostBuiltin::Document) {
                        d.root
                    } else {
                        return Ok(None);
                    };
                    let obs_id = cur_id.unwrap_or_else(|| d.create_mutation_observer());
                    d.observe_mutations(obs_id, nid, init)?;
                    Ok(if cur_id.is_none() { Some(obs_id) } else { None })
                })?;
                if let Some(id) = new_id {
                    vm.set_own_slot_name(recv, KEY_OBS_DOC_ID, JsWord::from_int(id as i32))?;
                }
            } else if target_w.as_elem_id().is_some() {
                if let Some(t_aid) = vm.get_obj_prop_by_name(oid, KEY_OBS_TARGETS).and_then(|w| w.as_arr_id()) {
                    let already = vm.arrays.get(t_aid as usize).is_some_and(|arr| {
                        arr.iter().any(|w| {
                            w.as_obj_id()
                                .and_then(|to| vm.get_obj_prop_by_name(to, "elem"))
                                == Some(target_w)
                        })
                    });
                    if !already {
                        let entry = vm.alloc_obj(None)?;
                        let obs_uid = vm.get_obj_prop_by_name(oid, KEY_OBS_UID).unwrap_or(JsWord::from_int(0));
                        let target_nid = target_w.as_elem_id().map_or(0i32, |id| id as i32);
                        vm.set_own_slot_name(entry, "elem", target_w)?;
                        vm.set_own_slot_name(entry, "obs_id", obs_uid)?;
                        vm.set_own_slot_name(entry, "target_nid", JsWord::from_int(target_nid))?;
                        vm.set_own_slot_name(entry, "last_isect", JsWord::NULL)?;
                        vm.set_own_slot_name(entry, "last_ratio", JsWord::from_f64(-1.0))?;
                        vm.set_own_slot_name(entry, "last_bucket", JsWord::from_int(-2))?;
                        vm.set_own_slot_name(entry, "last_w", JsWord::from_f64(-1.0))?;
                        vm.set_own_slot_name(entry, "last_h", JsWord::from_f64(-1.0))?;
                        if let Some(arr) = vm.arrays.get_mut(t_aid as usize) {
                            arr.push(entry);
                        }
                    }
                }
            }
            Ok(JsWord::UNDEFINED)
        }
        "unobserve" => {
            let target_w = args.first().copied().unwrap_or(JsWord::UNDEFINED);
            if let Some(t_aid) = vm.get_obj_prop_by_name(oid, KEY_OBS_TARGETS).and_then(|w| w.as_arr_id()) {
                let kept: Vec<JsWord> = vm
                    .arrays
                    .get(t_aid as usize)
                    .map(|arr| {
                        arr.iter()
                            .copied()
                            .filter(|w| {
                                w.as_obj_id()
                                    .and_then(|to| vm.get_obj_prop_by_name(to, "elem"))
                                    != Some(target_w)
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                if let Some(arr) = vm.arrays.get_mut(t_aid as usize) {
                    *arr = kept;
                }
            }
            Ok(JsWord::UNDEFINED)
        }
        "disconnect" => {
            if obs_kind == "MutationObserver" {
                let id_opt = vm
                    .get_obj_prop_by_name(oid, KEY_OBS_DOC_ID)
                    .and_then(|w| w.as_int());
                if let Some(id) = id_opt.filter(|&id| id >= 0) {
                    vm.with_doc_mut(doc, |_vm, d| {
                        d.disconnect_mutation_observer(id as usize);
                        Ok(())
                    })?;
                }
            }
            if let Some(t_aid) = vm.get_obj_prop_by_name(oid, KEY_OBS_TARGETS).and_then(|w| w.as_arr_id()) {
                if let Some(arr) = vm.arrays.get_mut(t_aid as usize) {
                    arr.clear();
                }
            }
            if let Some(q_aid) = vm.get_obj_prop_by_name(oid, KEY_OBS_QUEUE).and_then(|w| w.as_arr_id()) {
                if let Some(arr) = vm.arrays.get_mut(q_aid as usize) {
                    arr.clear();
                }
            }
            Ok(JsWord::UNDEFINED)
        }
        "takeRecords" => {
            let mut out = vm
                .get_obj_prop_by_name(oid, KEY_OBS_QUEUE)
                .and_then(|w| w.as_arr_id())
                .and_then(|q_aid| vm.arrays.get_mut(q_aid as usize).map(std::mem::take))
                .unwrap_or_default();
            if obs_kind == "MutationObserver" {
                let id_opt = vm
                    .get_obj_prop_by_name(oid, KEY_OBS_DOC_ID)
                    .and_then(|w| w.as_int());
                if let Some(id) = id_opt.filter(|&id| id >= 0) {
                    let recs = vm.with_doc_mut(doc, |_vm, d| {
                        Ok(d.take_mutation_records(id as usize))
                    })?;
                    for rec in recs {
                        out.push(mutation_record_to_js(vm, &rec)?);
                    }
                }
            }
            vm.alloc_arr(out)
        }
        _ => Err(JsTrap::TypeError(format!("unknown Observer.{name}"))),
    }
}


#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct ObserverFlushStats {
    pub mutations: usize,
    pub ce_reactions: usize,
}

pub(crate) fn flush_microtask_observers(vm: &mut RegVm, doc: Option<&mut Document>) -> Result<(), JsTrap> {
    let _ = flush_microtask_observers_counted(vm, doc)?;
    Ok(())
}

pub(crate) fn flush_microtask_observers_counted(
    vm: &mut RegVm,
    mut doc: Option<&mut Document>,
) -> Result<ObserverFlushStats, JsTrap> {
    let mut stats = ObserverFlushStats::default();
    vm.with_doc_mut(doc.as_deref_mut(), |vm, d| sync_dirty_css_styles(vm, d))?;
    for _ in 0..16 {
        let mut did_work = false;
        let has_ce = !doc
            .as_deref()
            .unwrap_or(&vm.detached_dom)
            .custom_elements
            .events()
            .is_empty();
        if has_ce {
            let ce_n = flush_ce_reactions_opt(vm, doc.as_deref_mut())?;
            stats.ce_reactions = stats.ce_reactions.saturating_add(ce_n);
            if ce_n > 0 {
                did_work = true;
            }
        }
        let has_mo = doc
            .as_deref()
            .unwrap_or(&vm.detached_dom)
            .mutation_observers
            .has_pending_records();
        if has_mo {
            let mos = vm
                .syms
                .get(KEY_MO_INSTANCES)
                .and_then(|s| vm.globals.get(&s))
                .and_then(|w| w.as_arr_id())
                .and_then(|aid| vm.arrays.get(aid as usize).cloned())
                .unwrap_or_default();
            let mo_ids: Vec<(JsWord, u32, usize)> = mos
                .into_iter()
                .filter_map(|mo| {
                    let oid = mo.as_obj_id()?;
                    let obs_id = vm
                        .get_obj_prop_by_name(oid, KEY_OBS_DOC_ID)
                        .and_then(|w| w.as_int())
                        .filter(|&id| id >= 0)?;
                    Some((mo, oid, obs_id as usize))
                })
                .collect();
            let batches = vm.with_doc_mut(doc.as_deref_mut(), |_vm, d| {
                let mut out = Vec::new();
                for (mo, oid, obs_id) in mo_ids {
                    let recs = d.take_mutation_records(obs_id);
                    if !recs.is_empty() {
                        out.push((mo, oid, recs));
                    }
                }
                Ok(out)
            })?;
            for (mo, oid, recs) in batches {
                did_work = true;
                stats.mutations = stats.mutations.saturating_add(recs.len());
                let mut js_recs = Vec::with_capacity(recs.len());
                for rec in &recs {
                    js_recs.push(mutation_record_to_js(vm, rec)?);
                }
                let arr_w = vm.alloc_arr(js_recs)?;
                if let Some(cb) = vm
                    .get_obj_prop_by_name(oid, KEY_OBS_CB)
                    .filter(|&w| is_callable_word(w))
                {
                    let _ = vm.call_word(cb, mo, &[arr_w, mo], doc.as_deref_mut())?;
                }
            }
        }
        if !did_work {
            break;
        }
    }
    Ok(stats)
}

pub fn deliver_intersection_observers(
    vm: &mut RegVm,
    doc: &mut Document,
    bounds: &std::collections::HashMap<crate::html_dom::NodeId, crate::css_layout::RectU32>,
    viewport: (u32, u32),
) -> usize {
    let vw = viewport.0.max(1);
    let vh = viewport.1.max(1);
    vm.viewport_w = vw;
    vm.viewport_h = vh;
    vm.layout_bounds.clear();
    vm.layout_signed_bounds.clear();
    for (&nid, &r) in bounds {
        vm.layout_bounds.insert(nid as u32, (r.x, r.y, r.w, r.h));
        vm.layout_signed_bounds
            .insert(nid as u32, (r.x as f32, r.y as f32, r.w as f32, r.h as f32));
    }
    match eval_intersection_observers(vm, doc, vw as f32, vh as f32, |nid| {
        bounds.get(&nid).map(|r| (r.x, r.y, r.w, r.h))
    }) {
        Ok(cnt) => cnt,
        Err(trap) => {
            vm.blocked_traps.push(trap);
            0
        }
    }
}

pub(crate) fn sync_vm_layout_bounds(
    vm: &mut RegVm,
    layout: &crate::css_layout::LayoutScene,
) {
    vm.layout_bounds.clear();
    vm.layout_signed_bounds.clear();
    for r in &layout.hit_regions {
        vm.layout_bounds.entry(r.node_id as u32).or_insert((r.x, r.y, r.w, r.h));
        vm.layout_signed_bounds
            .entry(r.node_id as u32)
            .or_insert_with(|| r.signed_rect());
    }
}

pub(crate) fn evaluate_viewport_observers(
    vm: &mut RegVm,
    doc: &mut Document,
    layout: &crate::css_layout::LayoutScene,
    viewport_w: f32,
    viewport_h: f32,
) -> Result<(usize, usize), JsTrap> {
    vm.viewport_w = (viewport_w as u32).max(1);
    vm.viewport_h = (viewport_h as u32).max(1);
    sync_vm_layout_bounds(vm, layout);
    let int_total = eval_intersection_observers(vm, doc, viewport_w, viewport_h, |nid| {
        layout.bounds_of(nid)
    })?;
    let res_total = eval_resize_observers(vm, doc, layout)?;
    Ok((int_total, res_total))
}

fn eval_intersection_observers<F>(
    vm: &mut RegVm,
    doc: &mut Document,
    viewport_w: f32,
    viewport_h: f32,
    mut lookup_bounds: F,
) -> Result<usize, JsTrap>
where
    F: FnMut(crate::html_dom::NodeId) -> Option<(u32, u32, u32, u32)>,
{
    let mut int_total: usize = 0;
    let ios = vm
        .syms
        .get(KEY_IO_INSTANCES)
        .and_then(|s| vm.globals.get(&s))
        .and_then(|w| w.as_arr_id())
        .and_then(|aid| vm.arrays.get(aid as usize).cloned())
        .unwrap_or_default();
    let now_ms = performance_now_ms(vm);
    for io in ios {
        let Some(oid) = io.as_obj_id() else { continue };
        let Some(cb) = vm.get_obj_prop_by_name(oid, KEY_OBS_CB).filter(|&w| is_callable_word(w)) else {
            continue;
        };
        let (base_rx0, base_ry0, base_rx1, base_ry1) = if let Some(reid) = vm.get_obj_prop_by_name(oid, "root").and_then(|w| w.as_elem_id()) {
            let (rx, ry, rw, rh) = lookup_bounds(reid as usize).unwrap_or((0, 0, 0, 0));
            (f64::from(rx), f64::from(ry), f64::from(rx) + f64::from(rw), f64::from(ry) + f64::from(rh))
        } else {
            (0.0, 0.0, f64::from(viewport_w), f64::from(viewport_h))
        };
        let rm_raw = get_obj_str_prop(vm, oid, "rootMargin").unwrap_or_default();
        let margins = parse_root_margin_4(&rm_raw);
        let root_w = (base_rx1 - base_rx0).max(0.0);
        let root_h = (base_ry1 - base_ry0).max(0.0);
        let rx0 = base_rx0 - resolve_margin_px(margins[3], root_w);
        let ry0 = base_ry0 - resolve_margin_px(margins[0], root_h);
        let rx1 = base_rx1 + resolve_margin_px(margins[1], root_w);
        let ry1 = base_ry1 + resolve_margin_px(margins[2], root_h);
        let thresholds: Vec<f64> = vm
            .get_obj_prop_by_name(oid, KEY_OBS_THRESHOLDS)
            .and_then(|w| w.as_arr_id())
            .and_then(|aid| vm.arrays.get(aid as usize))
            .map(|arr| arr.iter().filter_map(|w| w.as_f64()).collect())
            .filter(|v: &Vec<f64>| !v.is_empty())
            .unwrap_or_else(|| vec![0.0]);
        let min_threshold = thresholds.first().copied().unwrap_or(0.0);
        let targets = vm
            .get_obj_prop_by_name(oid, KEY_OBS_TARGETS)
            .and_then(|w| w.as_arr_id())
            .and_then(|aid| vm.arrays.get(aid as usize).cloned())
            .unwrap_or_default();
        let mut entries = Vec::new();
        for t_word in targets {
            let Some(toid) = t_word.as_obj_id() else { continue };
            let Some(elem) = vm.get_obj_prop_by_name(toid, "elem") else { continue };
            let Some(eid) = elem.as_elem_id() else { continue };
            let bounds = lookup_bounds(eid as usize);
            let (tx, ty, tw, th) = bounds.unwrap_or((0, 0, 0, 0));
            let (tx0, ty0, tw_f, th_f) = (f64::from(tx), f64::from(ty), f64::from(tw), f64::from(th));
            let (tx1, ty1) = (tx0 + tw_f, ty0 + th_f);
            let ix0 = tx0.max(rx0);
            let iy0 = ty0.max(ry0);
            let ix1 = tx1.min(rx1);
            let iy1 = ty1.min(ry1);
            let iw = (ix1 - ix0).max(0.0);
            let ih = (iy1 - iy0).max(0.0);
            let inter_area = iw * ih;
            let target_area = tw_f * th_f;
            let geom_isect = bounds.is_some()
                && ix1 >= ix0
                && iy1 >= iy0
                && (iw > 0.0 || ih > 0.0 || (tx0 >= rx0 && tx0 <= rx1 && ty0 >= ry0 && ty0 <= ry1));
            let ratio = if !geom_isect {
                0.0
            } else if target_area > 0.0 {
                (inter_area / target_area).min(1.0).max(0.0)
            } else {
                1.0
            };
            let bucket = threshold_bucket(geom_isect, ratio, &thresholds);
            let is_isect = geom_isect && (ratio + 1e-9 >= min_threshold || min_threshold == 0.0);
            let ir_nonempty = is_isect && iw > 0.0 && ih > 0.0;
            let prev_isect = vm.get_obj_prop_by_name(toid, "last_isect").unwrap_or(JsWord::NULL);
            let prev_bucket = vm
                .get_obj_prop_by_name(toid, "last_bucket")
                .and_then(|w| w.as_int())
                .unwrap_or(-2);
            let prev_ir_nonempty = vm
                .get_obj_prop_by_name(toid, "last_ir_nonempty")
                .is_some_and(|w| w == JsWord::TRUE);
            let next_isect = JsWord::from_bool(is_isect);
            if prev_isect == JsWord::NULL
                || bucket != prev_bucket
                || (ir_nonempty && !prev_ir_nonempty)
            {
                vm.set_own_slot_name(t_word, "last_isect", next_isect)?;
                vm.set_own_slot_name(t_word, "last_ratio", JsWord::from_f64(ratio))?;
                vm.set_own_slot_name(t_word, "last_bucket", JsWord::from_int(bucket))?;
                vm.set_own_slot_name(t_word, "last_ir_nonempty", JsWord::from_bool(ir_nonempty))?;
                let entry = vm.alloc_obj(None)?;
                let bcr = make_dom_rect_obj(vm, tx0, ty0, tw_f, th_f)?;
                let ir = make_dom_rect_obj(vm, ix0, iy0, iw, ih)?;
                let rb = make_dom_rect_obj(vm, rx0, ry0, (rx1 - rx0).max(0.0), (ry1 - ry0).max(0.0))?;
                for (k, v) in [
                    ("target", elem),
                    ("isIntersecting", next_isect),
                    ("intersectionRatio", JsWord::from_f64(ratio)),
                    ("boundingClientRect", bcr),
                    ("intersectionRect", ir),
                    ("rootBounds", rb),
                    ("time", JsWord::from_f64(now_ms)),
                ] {
                    vm.set_own_slot_name(entry, k, v)?;
                }
                entries.push(entry);
            }
        }
        if !entries.is_empty() {
            int_total = int_total.saturating_add(entries.len());
            let arr_w = vm.alloc_arr(entries)?;
            let _ = vm.call_word(cb, io, &[arr_w, io], Some(doc))?;
        }
    }
    Ok(int_total)
}

fn eval_resize_observers(
    vm: &mut RegVm,
    doc: &mut Document,
    layout: &crate::css_layout::LayoutScene,
) -> Result<usize, JsTrap> {
    let mut res_total: usize = 0;
    let ros = vm
        .syms
        .get(KEY_RO_INSTANCES)
        .and_then(|s| vm.globals.get(&s))
        .and_then(|w| w.as_arr_id())
        .and_then(|aid| vm.arrays.get(aid as usize).cloned())
        .unwrap_or_default();
    for ro in ros {
        let Some(oid) = ro.as_obj_id() else { continue };
        let Some(cb) = vm.get_obj_prop_by_name(oid, KEY_OBS_CB).filter(|&w| is_callable_word(w)) else {
            continue;
        };
        let targets = vm
            .get_obj_prop_by_name(oid, KEY_OBS_TARGETS)
            .and_then(|w| w.as_arr_id())
            .and_then(|aid| vm.arrays.get(aid as usize).cloned())
            .unwrap_or_default();
        let mut entries = Vec::new();
        for t_word in targets {
            let Some(toid) = t_word.as_obj_id() else { continue };
            let Some(elem) = vm.get_obj_prop_by_name(toid, "elem") else { continue };
            let Some(eid) = elem.as_elem_id() else { continue };
            let (_, _, w, h) = layout.bounds_of(eid as usize).unwrap_or((0, 0, 0, 0));
            let (wf, hf) = (f64::from(w), f64::from(h));
            let prev_w = vm.get_obj_prop_by_name(toid, "last_w").and_then(|v| v.as_f64()).unwrap_or(-1.0);
            let prev_h = vm.get_obj_prop_by_name(toid, "last_h").and_then(|v| v.as_f64()).unwrap_or(-1.0);
            if (wf - prev_w).abs() > 1e-6 || (hf - prev_h).abs() > 1e-6 {
                vm.set_own_slot_name(t_word, "last_w", JsWord::from_f64(wf))?;
                vm.set_own_slot_name(t_word, "last_h", JsWord::from_f64(hf))?;
                let entry = vm.alloc_obj(None)?;
                let crect = make_dom_rect_obj(vm, 0.0, 0.0, wf, hf)?;
                let sz_obj = vm.alloc_obj(None)?;
                vm.set_own_slot_name(sz_obj, "inlineSize", JsWord::from_f64(wf))?;
                vm.set_own_slot_name(sz_obj, "blockSize", JsWord::from_f64(hf))?;
                let sz_arr = vm.alloc_arr(vec![sz_obj])?;
                for (k, v) in [
                    ("target", elem),
                    ("contentRect", crect),
                    ("borderBoxSize", sz_arr),
                    ("contentBoxSize", sz_arr),
                ] {
                    vm.set_own_slot_name(entry, k, v)?;
                }
                entries.push(entry);
            }
        }
        if !entries.is_empty() {
            res_total = res_total.saturating_add(entries.len());
            let arr_w = vm.alloc_arr(entries)?;
            let _ = vm.call_word(cb, ro, &[arr_w, ro], Some(doc))?;
        }
    }
    Ok(res_total)
}

