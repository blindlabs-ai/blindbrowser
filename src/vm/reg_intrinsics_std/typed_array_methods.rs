//! Unified `%TypedArray%.prototype` methods for `Uint8Array` (`u8a_id`) and all
//! 10 `TypedArray` WebClasses (`Int8Array`..`BigUint64Array`).

use crate::constants::vm_sentinels::{KEY_KIND, KEY_TA_ARR, KEY_TA_KIND, KEY_TA_LEN, KEY_TA_OFFSET};
use crate::html_dom::Document;
use crate::nanbox::JsWord;
use crate::reg_intrinsics::alloc_builtin_iter;
use crate::reg_intrinsics::reg_webapi::{webapi_clamp_u8, webapi_u8a_subarray};
use crate::reg_intrinsics_std::host_ctors::{call_object_proto_method, is_object_proto_method};
use crate::reg_vm::RegVm;
use crate::zero_js_ast::JsTrap;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TaKind {
    I8,
    U8,
    U8C,
    I16,
    U16,
    I32,
    U32,
    F32,
    F64,
    BI64,
    BU64,
}

impl TaKind {
    fn from_name(s: &str) -> Option<Self> {
        match s {
            "Int8Array" => Some(Self::I8),
            "Uint8Array" => Some(Self::U8),
            "Uint8ClampedArray" => Some(Self::U8C),
            "Int16Array" => Some(Self::I16),
            "Uint16Array" => Some(Self::U16),
            "Int32Array" => Some(Self::I32),
            "Uint32Array" => Some(Self::U32),
            "Float32Array" => Some(Self::F32),
            "Float64Array" => Some(Self::F64),
            "BigInt64Array" => Some(Self::BI64),
            "BigUint64Array" => Some(Self::BU64),
            _ => None,
        }
    }

    fn as_str(self) -> &'static str {
        match self {
            Self::I8 => "Int8Array",
            Self::U8 => "Uint8Array",
            Self::U8C => "Uint8ClampedArray",
            Self::I16 => "Int16Array",
            Self::U16 => "Uint16Array",
            Self::I32 => "Int32Array",
            Self::U32 => "Uint32Array",
            Self::F32 => "Float32Array",
            Self::F64 => "Float64Array",
            Self::BI64 => "BigInt64Array",
            Self::BU64 => "BigUint64Array",
        }
    }

    fn bpe(self) -> usize {
        match self {
            Self::I8 | Self::U8 | Self::U8C => 1,
            Self::I16 | Self::U16 => 2,
            Self::I32 | Self::U32 | Self::F32 => 4,
            Self::F64 | Self::BI64 | Self::BU64 => 8,
        }
    }
}

struct TaView {
    uid: u32,
    off: usize,
    len: usize,
    kind: TaKind,
    is_u8a_word: bool,
}

fn inspect_ta(vm: &RegVm, recv: JsWord) -> Option<TaView> {
    if let Some(uid) = recv.as_u8a_id() {
        let len = vm.u8arrays.get(uid as usize).map_or(0, Vec::len);
        return Some(TaView {
            uid,
            off: 0,
            len,
            kind: TaKind::U8,
            is_u8a_word: true,
        });
    }
    let oid = recv.as_obj_id()?;
    let kind_w = vm.get_obj_prop_by_name(oid, KEY_KIND)?;
    let kind_sid = kind_w.as_str_id()?;
    if vm.strings.get(kind_sid as usize).map(String::as_str) != Some("TypedArray") {
        return None;
    }
    let uid = vm.get_obj_prop_by_name(oid, KEY_TA_ARR)?.as_u8a_id()?;
    let ta_sid = vm.get_obj_prop_by_name(oid, KEY_TA_KIND)?.as_str_id()?;
    let ta_name = vm.strings.get(ta_sid as usize)?.as_str();
    let kind = TaKind::from_name(ta_name)?;
    let off = vm
        .get_obj_prop_by_name(oid, KEY_TA_OFFSET)
        .map_or(0, |w| vm.to_num(w).max(0.0) as usize);
    let len = vm
        .get_obj_prop_by_name(oid, KEY_TA_LEN)
        .map_or(0, |w| vm.to_num(w).max(0.0) as usize);
    Some(TaView {
        uid,
        off,
        len,
        kind,
        is_u8a_word: false,
    })
}

fn to_i64_wrap(n: f64) -> i64 {
    if !n.is_finite() || n == 0.0 {
        return 0;
    }
    let t = n.trunc();
    if t.abs() <= 9_007_199_254_740_991.0 {
        return t as i64;
    }
    let m = t.rem_euclid(4_294_967_296.0);
    if m >= 2_147_483_648.0 {
        (m - 4_294_967_296.0) as i64
    } else {
        m as i64
    }
}

fn ta_to_num(vm: &mut RegVm, val: JsWord) -> Result<f64, JsTrap> {
    if val.as_bigint_id().is_some() {
        return vm.throw_error_kind("TypeError", "Cannot convert a BigInt value to a number");
    }
    if val
        .as_str_id()
        .is_some_and(|sid| vm.sym_descs.contains_key(&sid))
    {
        return vm.throw_error_kind("TypeError", "Cannot convert a Symbol value to a number");
    }
    Ok(vm.to_num(val))
}

fn read_ta_elem(vm: &mut RegVm, uid: u32, byte_off: usize, kind: TaKind) -> Result<JsWord, JsTrap> {
    let bpe = kind.bpe();
    let mut b = [0u8; 8];
    if let Some(sl) = vm
        .u8arrays
        .get(uid as usize)
        .and_then(|v| v.get(byte_off..byte_off.saturating_add(bpe)))
    {
        b[..bpe].copy_from_slice(sl);
    }
    match kind {
        TaKind::I8 => Ok(JsWord::from_int(i32::from(b[0] as i8))),
        TaKind::U8 | TaKind::U8C => Ok(JsWord::from_int(i32::from(b[0]))),
        TaKind::I16 => Ok(JsWord::from_int(i32::from(i16::from_le_bytes([b[0], b[1]])))),
        TaKind::U16 => Ok(JsWord::from_int(i32::from(u16::from_le_bytes([b[0], b[1]])))),
        TaKind::I32 => Ok(JsWord::from_int(i32::from_le_bytes([b[0], b[1], b[2], b[3]]))),
        TaKind::U32 => Ok(JsWord::from_num(f64::from(u32::from_le_bytes([
            b[0], b[1], b[2], b[3],
        ])))),
        TaKind::F32 => Ok(JsWord::from_num(f64::from(f32::from_le_bytes([
            b[0], b[1], b[2], b[3],
        ])))),
        TaKind::F64 => Ok(JsWord::from_num(f64::from_le_bytes(b))),
        TaKind::BI64 => vm.alloc_bigint(i128::from(i64::from_le_bytes(b))),
        TaKind::BU64 => vm.alloc_bigint(i128::from(u64::from_le_bytes(b))),
    }
}

fn write_ta_elem(
    vm: &mut RegVm,
    uid: u32,
    byte_off: usize,
    kind: TaKind,
    val: JsWord,
) -> Result<(), JsTrap> {
    let bpe = kind.bpe();
    let mut b = [0u8; 8];
    match kind {
        TaKind::I8 => {
            let n = ta_to_num(vm, val)?;
            b[0] = (to_i64_wrap(n) as i8) as u8;
        }
        TaKind::U8 => {
            let n = ta_to_num(vm, val)?;
            b[0] = to_i64_wrap(n) as u8;
        }
        TaKind::U8C => {
            let n = ta_to_num(vm, val)?;
            b[0] = webapi_clamp_u8(n);
        }
        TaKind::I16 => {
            let n = ta_to_num(vm, val)?;
            b[..2].copy_from_slice(&(to_i64_wrap(n) as i16).to_le_bytes());
        }
        TaKind::U16 => {
            let n = ta_to_num(vm, val)?;
            b[..2].copy_from_slice(&(to_i64_wrap(n) as u16).to_le_bytes());
        }
        TaKind::I32 => {
            let n = ta_to_num(vm, val)?;
            b[..4].copy_from_slice(&(to_i64_wrap(n) as i32).to_le_bytes());
        }
        TaKind::U32 => {
            let n = ta_to_num(vm, val)?;
            b[..4].copy_from_slice(&(to_i64_wrap(n) as u32).to_le_bytes());
        }
        TaKind::F32 => {
            let n = ta_to_num(vm, val)?;
            b[..4].copy_from_slice(&(n as f32).to_le_bytes());
        }
        TaKind::F64 => {
            let n = ta_to_num(vm, val)?;
            b[..8].copy_from_slice(&n.to_le_bytes());
        }
        TaKind::BI64 | TaKind::BU64 => {
            let Some(bid) = val.as_bigint_id() else {
                return vm.throw_error_kind("TypeError", "Cannot convert value to a BigInt");
            };
            let v = vm.bigint_val(bid);
            if kind == TaKind::BI64 {
                b[..8].copy_from_slice(&(v as i64).to_le_bytes());
            } else {
                b[..8].copy_from_slice(&(v as u64).to_le_bytes());
            }
        }
    }
    if let Some(slot) = vm
        .u8arrays
        .get_mut(uid as usize)
        .and_then(|v| v.get_mut(byte_off..byte_off.saturating_add(bpe)))
    {
        slot.copy_from_slice(&b[..bpe]);
    }
    Ok(())
}

fn collect_view_words(vm: &mut RegVm, view: &TaView) -> Result<Vec<JsWord>, JsTrap> {
    let bpe = view.kind.bpe();
    let mut items = Vec::with_capacity(view.len);
    for i in 0..view.len {
        let byte_off = view.off.saturating_add(i.saturating_mul(bpe));
        items.push(read_ta_elem(vm, view.uid, byte_off, view.kind)?);
    }
    Ok(items)
}

fn alloc_ta_kind_from_words(
    vm: &mut RegVm,
    kind: TaKind,
    is_u8a_word: bool,
    items: &[JsWord],
    doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    if is_u8a_word {
        let mut bytes = Vec::with_capacity(items.len());
        for &w in items {
            let n = ta_to_num(vm, w)?;
            bytes.push(to_i64_wrap(n) as u8);
        }
        return vm.alloc_u8a(bytes);
    }
    let ctor = vm
        .syms
        .get(kind.as_str())
        .and_then(|s| vm.globals.get(&s).copied())
        .ok_or_else(|| JsTrap::TypeError(format!("missing constructor {}", kind.as_str())))?;
    let ta_obj = vm.new_call(ctor, &[JsWord::from_int(items.len() as i32)], doc)?;
    if let Some(oid) = ta_obj.as_obj_id() {
        if let Some(dst_uid) = vm.get_obj_prop_by_name(oid, KEY_TA_ARR).and_then(|w| w.as_u8a_id())
        {
            let bpe = kind.bpe();
            for (i, &w) in items.iter().enumerate() {
                write_ta_elem(vm, dst_uid, i.saturating_mul(bpe), kind, w)?;
            }
        }
    }
    Ok(ta_obj)
}

fn alloc_ta_from_words(
    vm: &mut RegVm,
    view: &TaView,
    items: &[JsWord],
    doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    alloc_ta_kind_from_words(vm, view.kind, view.is_u8a_word, items, doc)
}

fn norm_ta_idx(vm: &RegVm, w: Option<JsWord>, len: usize, default: usize) -> usize {
    let Some(val) = w.filter(|&x| x != JsWord::UNDEFINED) else {
        return default;
    };
    let n = vm.to_num(val);
    if n.is_nan() {
        return 0;
    }
    let t = n.trunc();
    if t < 0.0 {
        let s = len as f64 + t;
        if s <= 0.0 { 0 } else { s as usize }
    } else if t >= len as f64 {
        len
    } else {
        t as usize
    }
}

fn resolve_rel_idx(vm: &RegVm, w: JsWord, len: usize) -> Option<usize> {
    let n = vm.to_num(w);
    let t = if n.is_nan() { 0.0 } else { n.trunc() };
    let pos = if t < 0.0 { len as f64 + t } else { t };
    if !pos.is_finite() || pos < 0.0 || pos >= len as f64 {
        None
    } else {
        Some(pos as usize)
    }
}

fn cmp_ta_default(vm: &RegVm, kind: TaKind, a: JsWord, b: JsWord) -> std::cmp::Ordering {
    match kind {
        TaKind::BI64 => {
            let va = a.as_bigint_id().map_or(0, |id| vm.bigint_val(id) as i64);
            let vb = b.as_bigint_id().map_or(0, |id| vm.bigint_val(id) as i64);
            va.cmp(&vb)
        }
        TaKind::BU64 => {
            let va = a.as_bigint_id().map_or(0, |id| vm.bigint_val(id) as u64);
            let vb = b.as_bigint_id().map_or(0, |id| vm.bigint_val(id) as u64);
            va.cmp(&vb)
        }
        _ => {
            let x = vm.to_num(a);
            let y = vm.to_num(b);
            match (x.is_nan(), y.is_nan()) {
                (true, true) => std::cmp::Ordering::Equal,
                (true, false) => std::cmp::Ordering::Greater,
                (false, true) => std::cmp::Ordering::Less,
                (false, false) => {
                    if x < y {
                        std::cmp::Ordering::Less
                    } else if x > y {
                        std::cmp::Ordering::Greater
                    } else if x == 0.0 && y == 0.0 {
                        let nx = x.is_sign_negative();
                        let ny = y.is_sign_negative();
                        match (nx, ny) {
                            (true, false) => std::cmp::Ordering::Less,
                            (false, true) => std::cmp::Ordering::Greater,
                            _ => std::cmp::Ordering::Equal,
                        }
                    } else {
                        std::cmp::Ordering::Equal
                    }
                }
            }
        }
    }
}

fn sort_ta_items(
    vm: &mut RegVm,
    kind: TaKind,
    items: &mut [JsWord],
    cmp: JsWord,
    mut doc: Option<&mut Document>,
) -> Result<(), JsTrap> {
    if vm.is_callable_word(cmp) {
        vm.with_pinned_scope(|vm| {
            vm.pin_gc_word(cmp);
            vm.pin_slice(items);
            let mut trap_err: Option<JsTrap> = None;
            crate::util_sort::sort_stable_by(items, |&a, &b| {
                if trap_err.is_some() {
                    return std::cmp::Ordering::Equal;
                }
                match vm.call_word(cmp, JsWord::UNDEFINED, &[a, b], doc.as_deref_mut()) {
                    Ok(r) => {
                        let n = vm.to_num(r);
                        if n < 0.0 {
                            std::cmp::Ordering::Less
                        } else if n > 0.0 {
                            std::cmp::Ordering::Greater
                        } else {
                            std::cmp::Ordering::Equal
                        }
                    }
                    Err(e) => {
                        trap_err = Some(e);
                        std::cmp::Ordering::Equal
                    }
                }
            });
            if let Some(e) = trap_err {
                return Err(e);
            }
            Ok(())
        })
    } else {
        crate::util_sort::sort_stable_by(items, |&a, &b| cmp_ta_default(vm, kind, a, b));
        Ok(())
    }
}

fn same_value_zero_ta(vm: &RegVm, a: JsWord, b: JsWord) -> bool {
    if let (Some(x), Some(y)) = (a.as_f64(), b.as_f64()) {
        return (x.is_nan() && y.is_nan()) || x == y;
    }
    vm.strict_eq(a, b)
}

fn read_set_source(
    vm: &mut RegVm,
    src: JsWord,
    mut doc: Option<&mut Document>,
) -> Result<Vec<JsWord>, JsTrap> {
    if let Some(sv) = inspect_ta(vm, src) {
        return collect_view_words(vm, &sv);
    }
    if let Some(aid) = src.as_arr_id() {
        return Ok(vm.arrays.get(aid as usize).cloned().unwrap_or_default());
    }
    if src.as_obj_id().is_some() {
        let len_w = vm.get_prop_by_name_val(src, "length", doc.as_deref_mut())?;
        let n = vm.to_num(len_w);
        if n.is_finite() && n > 1_048_576.0 {
            return vm.throw_error_kind("RangeError", "Invalid typed array length");
        }
        let len = if n.is_finite() && n > 0.0 {
            n as usize
        } else {
            0
        };
        let mut out = Vec::with_capacity(len);
        for i in 0..len {
            out.push(vm.get_index_word(
                src,
                JsWord::from_int(i as i32),
                false,
                doc.as_deref_mut(),
            )?);
        }
        return Ok(out);
    }
    Ok(Vec::new())
}

fn collect_ta_from_source(
    vm: &mut RegVm,
    src: JsWord,
    mut doc: Option<&mut Document>,
) -> Result<Vec<JsWord>, JsTrap> {
    if let Some(sid) = src.as_set_id() {
        return Ok(super::collections_ht::coll_live_pairs(vm, false, sid)
            .into_iter()
            .map(|(v, _)| v)
            .collect());
    }
    if let Some(mid) = src.as_map_id() {
        let pairs = super::collections_ht::coll_live_pairs(vm, true, mid);
        let mut out = Vec::with_capacity(pairs.len());
        for (k, v) in pairs {
            out.push(vm.alloc_arr(vec![k, v])?);
        }
        return Ok(out);
    }
    if let Some(str_id) = src.as_str_id() {
        if !vm.sym_descs.contains_key(&str_id) {
            let chars: Vec<String> = vm
                .strings
                .get(str_id as usize)
                .map_or_else(Vec::new, |s| s.chars().map(|c| c.to_string()).collect());
            let mut out = Vec::with_capacity(chars.len());
            for ch in chars {
                out.push(vm.alloc_str(ch));
            }
            return Ok(out);
        }
        return Ok(Vec::new());
    }
    if src.as_obj_id().is_some() && inspect_ta(vm, src).is_none() {
        let sym_w = vm
            .get_symbol_static_prop("iterator")?
            .unwrap_or(JsWord::UNDEFINED);
        if vm
            .get_index_word(src, sym_w, false, doc.as_deref_mut())
            .is_ok_and(|f| vm.is_callable_word(f))
        {
            return vm.collect_iterable_words(src, doc);
        }
    }
    read_set_source(vm, src, doc)
}

pub(crate) fn typed_array_static_from_of(
    vm: &mut RegVm,
    kind: TaKind,
    is_of: bool,
    args: &[JsWord],
    mut doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    let items: Vec<JsWord> = if is_of {
        args.to_vec()
    } else {
        let src = args.first().copied().unwrap_or(JsWord::UNDEFINED);
        let map_fn_opt = match args.get(1).copied() {
            Some(mf) if mf != JsWord::UNDEFINED => {
                if !vm.is_callable_word(mf) {
                    return vm.throw_error_kind(
                        "TypeError",
                        &format!("{}.from mapFn is not a function", kind.as_str()),
                    );
                }
                Some(mf)
            }
            _ => None,
        };
        if src.is_nullish() {
            return vm.throw_error_kind(
                "TypeError",
                "Cannot convert undefined or null to object",
            );
        }
        let this_arg = args.get(2).copied().unwrap_or(JsWord::UNDEFINED);
        let mut collected = collect_ta_from_source(vm, src, doc.as_deref_mut())?;
        if let Some(map_fn) = map_fn_opt {
            vm.with_pinned_scope(|vm| {
                vm.pin_slice(&[map_fn, this_arg]);
                vm.pin_slice(&collected);
                for (idx, item) in collected.iter_mut().enumerate() {
                    let r = vm.call_word(
                        map_fn,
                        this_arg,
                        &[*item, JsWord::from_int(idx as i32)],
                        doc.as_deref_mut(),
                    )?;
                    vm.pin_gc_word(r);
                    *item = r;
                }
                Ok::<(), JsTrap>(())
            })?;
        }
        collected
    };
    alloc_ta_kind_from_words(vm, kind, kind == TaKind::U8, &items, doc)
}

pub(crate) fn typed_array_static_call(
    vm: &mut RegVm,
    name: &str,
    args: &[JsWord],
    doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    let parsed = match name {
        "from" | "\x01ta_static_from" => Some((TaKind::U8, false)),
        "of" | "\x01ta_static_of" => Some((TaKind::U8, true)),
        _ => name
            .strip_prefix('\x01')
            .and_then(|rest| rest.split_once(':'))
            .and_then(|(k, op)| {
                let kind = TaKind::from_name(k)?;
                let is_of = match op {
                    "from" => false,
                    "of" => true,
                    _ => return None,
                };
                Some((kind, is_of))
            }),
    };
    let Some((kind, is_of)) = parsed else {
        return Err(JsTrap::TypeError(format!("unknown host method {name}")));
    };
    typed_array_static_from_of(vm, kind, is_of, args, doc)
}

pub(crate) fn try_call_typed_array_method(
    vm: &mut RegVm,
    recv: JsWord,
    name: &str,
    args: &[JsWord],
    mut doc: Option<&mut Document>,
) -> Result<Option<JsWord>, JsTrap> {
    let Some(view) = inspect_ta(vm, recv) else {
        return Ok(None);
    };
    let bpe = view.kind.bpe();
    let res = match name {
        "at" => {
            let arg = args.first().copied().unwrap_or(JsWord::UNDEFINED);
            match resolve_rel_idx(vm, arg, view.len) {
                Some(idx) => {
                    read_ta_elem(vm, view.uid, view.off.saturating_add(idx * bpe), view.kind)?
                }
                None => JsWord::UNDEFINED,
            }
        }
        "subarray" => {
            if !view.is_u8a_word {
                return Ok(None);
            }
            let s = norm_ta_idx(vm, args.first().copied(), view.len, 0);
            let e = norm_ta_idx(vm, args.get(1).copied(), view.len, view.len);
            webapi_u8a_subarray(vm, view.uid, s, e)?
        }
        "slice" => {
            let s = norm_ta_idx(vm, args.first().copied(), view.len, 0);
            let e = norm_ta_idx(vm, args.get(1).copied(), view.len, view.len).max(s);
            let items = collect_view_words(vm, &view)?;
            alloc_ta_from_words(vm, &view, items.get(s..e).unwrap_or(&[]), doc)?
        }
        "toReversed" => {
            let mut items = collect_view_words(vm, &view)?;
            items.reverse();
            alloc_ta_from_words(vm, &view, &items, doc)?
        }
        "reverse" => {
            let mut items = collect_view_words(vm, &view)?;
            items.reverse();
            for (i, w) in items.into_iter().enumerate() {
                write_ta_elem(vm, view.uid, view.off.saturating_add(i * bpe), view.kind, w)?;
            }
            recv
        }
        "toSorted" => {
            let mut items = collect_view_words(vm, &view)?;
            let cmp = args.first().copied().unwrap_or(JsWord::UNDEFINED);
            sort_ta_items(vm, view.kind, &mut items, cmp, doc.as_deref_mut())?;
            alloc_ta_from_words(vm, &view, &items, doc)?
        }
        "sort" => {
            let mut items = collect_view_words(vm, &view)?;
            let cmp = args.first().copied().unwrap_or(JsWord::UNDEFINED);
            sort_ta_items(vm, view.kind, &mut items, cmp, doc)?;
            for (i, w) in items.into_iter().enumerate() {
                write_ta_elem(vm, view.uid, view.off.saturating_add(i * bpe), view.kind, w)?;
            }
            recv
        }
        "with" => {
            let arg0 = args.first().copied().unwrap_or(JsWord::UNDEFINED);
            let Some(idx) = resolve_rel_idx(vm, arg0, view.len) else {
                return vm.throw_error_kind("RangeError", "TypedArray.prototype.with index out of range");
            };
            let mut items = collect_view_words(vm, &view)?;
            if let Some(slot) = items.get_mut(idx) {
                *slot = args.get(1).copied().unwrap_or(JsWord::UNDEFINED);
            }
            alloc_ta_from_words(vm, &view, &items, doc)?
        }
        "fill" => {
            let val = args.first().copied().unwrap_or(JsWord::from_int(0));
            let s = norm_ta_idx(vm, args.get(1).copied(), view.len, 0);
            let e = norm_ta_idx(vm, args.get(2).copied(), view.len, view.len);
            for i in s..e {
                write_ta_elem(vm, view.uid, view.off.saturating_add(i * bpe), view.kind, val)?;
            }
            recv
        }
        "set" => {
            let dst_idx = args.get(1).map_or(0, |&w| vm.to_num(w).max(0.0) as usize);
            let src = args.first().copied().unwrap_or(JsWord::UNDEFINED);
            let src_items = read_set_source(vm, src, doc.as_deref_mut())?;
            for (i, w) in src_items.into_iter().enumerate() {
                let idx = dst_idx.saturating_add(i);
                if idx < view.len {
                    write_ta_elem(
                        vm,
                        view.uid,
                        view.off.saturating_add(idx * bpe),
                        view.kind,
                        w,
                    )?;
                }
            }
            JsWord::UNDEFINED
        }
        "map" | "filter" | "forEach" => {
            let cb = args.first().copied().unwrap_or(JsWord::UNDEFINED);
            let this_arg = args.get(1).copied().unwrap_or(JsWord::UNDEFINED);
            let items = collect_view_words(vm, &view)?;
            vm.with_pinned_scope(|vm| {
                vm.pin_slice(&[recv, cb, this_arg]);
                vm.pin_slice(&items);
                let mut out = Vec::new();
                for (i, &v) in items.iter().enumerate() {
                    let r = vm.call_word(
                        cb,
                        this_arg,
                        &[v, JsWord::from_int(i as i32), recv],
                        doc.as_deref_mut(),
                    )?;
                    if name == "map" {
                        vm.pin_gc_word(r);
                        out.push(r);
                    } else if name == "filter" && vm.is_truthy(r) {
                        out.push(v);
                    }
                }
                if name == "forEach" {
                    Ok(JsWord::UNDEFINED)
                } else {
                    alloc_ta_from_words(vm, &view, &out, doc)
                }
            })?
        }
        "find" | "findIndex" | "findLast" | "findLastIndex" => {
            let cb = args.first().copied().unwrap_or(JsWord::UNDEFINED);
            let this_arg = args.get(1).copied().unwrap_or(JsWord::UNDEFINED);
            let items = collect_view_words(vm, &view)?;
            let is_last = name.starts_with("findLast");
            let is_idx = name.ends_with("Index");
            let hit: Option<(usize, JsWord)> = vm.with_pinned_scope(|vm| {
                vm.pin_slice(&[recv, cb, this_arg]);
                vm.pin_slice(&items);
                let mut found: Option<(usize, JsWord)> = None;
                let iter: Box<dyn Iterator<Item = (usize, &JsWord)>> = if is_last {
                    Box::new(items.iter().enumerate().rev())
                } else {
                    Box::new(items.iter().enumerate())
                };
                for (i, &v) in iter {
                    let ok = vm.call_word(
                        cb,
                        this_arg,
                        &[v, JsWord::from_int(i as i32), recv],
                        doc.as_deref_mut(),
                    )?;
                    if vm.is_truthy(ok) {
                        found = Some((i, v));
                        break;
                    }
                }
                Ok::<_, JsTrap>(found)
            })?;
            if is_idx {
                JsWord::from_int(hit.map_or(-1, |(i, _)| i as i32))
            } else {
                hit.map_or(JsWord::UNDEFINED, |(_, v)| v)
            }
        }
        "every" | "some" => {
            let cb = args.first().copied().unwrap_or(JsWord::UNDEFINED);
            let this_arg = args.get(1).copied().unwrap_or(JsWord::UNDEFINED);
            let items = collect_view_words(vm, &view)?;
            let is_every = name == "every";
            let out = vm.with_pinned_scope(|vm| {
                vm.pin_slice(&[recv, cb, this_arg]);
                vm.pin_slice(&items);
                let mut res = is_every;
                for (i, &v) in items.iter().enumerate() {
                    let ok = vm.call_word(
                        cb,
                        this_arg,
                        &[v, JsWord::from_int(i as i32), recv],
                        doc.as_deref_mut(),
                    )?;
                    if is_every && !vm.is_truthy(ok) {
                        res = false;
                        break;
                    }
                    if !is_every && vm.is_truthy(ok) {
                        res = true;
                        break;
                    }
                }
                Ok::<_, JsTrap>(res)
            })?;
            JsWord::from_bool(out)
        }
        "reduce" | "reduceRight" => {
            let cb = args.first().copied().unwrap_or(JsWord::UNDEFINED);
            let items = collect_view_words(vm, &view)?;
            let is_right = name == "reduceRight";
            let (mut acc, indices): (JsWord, Vec<usize>) = if args.len() >= 2 {
                let idxs = if is_right {
                    (0..items.len()).rev().collect()
                } else {
                    (0..items.len()).collect()
                };
                (args[1], idxs)
            } else if !items.is_empty() {
                if is_right {
                    let last = items.len() - 1;
                    (items[last], (0..last).rev().collect())
                } else {
                    (items[0], (1..items.len()).collect())
                }
            } else {
                return vm.throw_error_kind(
                    "TypeError",
                    "Reduce of empty TypedArray with no initial value",
                );
            };
            vm.with_pinned_scope(|vm| {
                vm.pin_slice(&[recv, cb]);
                vm.pin_slice(&items);
                let acc_slot = vm.pin_slot(acc);
                for i in indices {
                    acc = vm.call_word(
                        cb,
                        JsWord::UNDEFINED,
                        &[acc, items[i], JsWord::from_int(i as i32), recv],
                        doc.as_deref_mut(),
                    )?;
                    vm.set_pinned_slot(acc_slot, acc);
                }
                Ok::<_, JsTrap>(acc)
            })?
        }
        "indexOf" | "includes" => {
            let needle = args.first().copied().unwrap_or(JsWord::UNDEFINED);
            let from = norm_ta_idx(vm, args.get(1).copied(), view.len, 0);
            let items = collect_view_words(vm, &view)?;
            let pos = items
                .get(from..)
                .and_then(|sl| {
                    sl.iter().position(|&v| {
                        if name == "includes" {
                            same_value_zero_ta(vm, v, needle)
                        } else {
                            vm.strict_eq(v, needle)
                        }
                    })
                })
                .map(|p| from + p);
            if name == "includes" {
                JsWord::from_bool(pos.is_some())
            } else {
                JsWord::from_int(pos.map_or(-1, |p| p as i32))
            }
        }
        "join" | "toString" => {
            let sep = if name == "join" {
                match args.first().copied() {
                    None | Some(JsWord::UNDEFINED) => ",".to_string(),
                    Some(w) => vm.to_js_string_word(w, doc.as_deref_mut())?,
                }
            } else {
                ",".to_string()
            };
            let items = collect_view_words(vm, &view)?;
            let joined: Vec<String> = items.iter().map(|&w| vm.format_word(w)).collect();
            vm.alloc_str(joined.join(&sep))
        }
        "keys" => {
            let ks: Vec<JsWord> = (0..view.len).map(|i| JsWord::from_int(i as i32)).collect();
            alloc_builtin_iter(vm, ks)?
        }
        "values" | "Symbol(Symbol.iterator)" => {
            let items = collect_view_words(vm, &view)?;
            alloc_builtin_iter(vm, items)?
        }
        "entries" => {
            let items = collect_view_words(vm, &view)?;
            let mut pairs = Vec::with_capacity(items.len());
            for (i, v) in items.into_iter().enumerate() {
                pairs.push(vm.alloc_arr(vec![JsWord::from_int(i as i32), v])?);
            }
            alloc_builtin_iter(vm, pairs)?
        }
        _ if is_object_proto_method(name) => {
            call_object_proto_method(vm, recv, name, args, doc)?
        }
        _ => {
            return Err(JsTrap::TypeError(format!(
                "unknown {}.{}",
                view.kind.as_str(),
                name
            )));
        }
    };
    Ok(Some(res))
}
