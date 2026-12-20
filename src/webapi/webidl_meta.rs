//! Lazy generic projector and WebIDL Sec. 3.7.4 receiver checker over `WEBIDL_META_TABLE`.

use super::webidl_nonnode_proto::recv_webidl_iface;
use super::webidl_table::{
    dag_inherits, find_iface_idx, pool_str, StrSpan, WebIdlIfaceMeta, WEBIDL_ALIAS_POOL,
    WEBIDL_ALL_IFACE_ACCESSORS, WEBIDL_CONST_ROWS, WEBIDL_META_TABLE, WEBIDL_METHODS,
    WEBIDL_STATIC_METHODS, WEBIDL_UNSCOPABLE_POOL,
};
use crate::html_dom::Document;
use crate::nanbox::{HostBuiltin, JsWord};
use crate::reg_vm::RegVm;

/// Result of a WebIDL Sec. 3.7.4 receiver brand/nullability check.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum ReceiverCheck {
    Ok(JsWord),
    TypeError(String),
}

fn norm_iface_name(iface: &str) -> &str {
    if iface == "HTMLDocument" {
        "Document"
    } else {
        iface
    }
}

/// Returns the compiled `WebIdlIfaceMeta` row for `iface` (normalizing `HTMLDocument -> Document`).
pub(crate) fn meta_for_iface(iface: &str) -> Option<(usize, &'static WebIdlIfaceMeta)> {
    let idx = find_iface_idx(norm_iface_name(iface))?;
    WEBIDL_META_TABLE.get(idx).map(|m| (idx, m))
}

/// Returns true if `iface` carries `[Global=...]` in compiled WebIDL (`Window`, etc.).
pub(crate) fn is_global_iface(iface: &str) -> bool {
    meta_for_iface(iface).is_some_and(|(_, m)| m.is_global)
}

/// Returns the compiled minimum required constructor argument count (`Function.length`)
/// for `iface`.
pub(crate) fn webidl_ctor_min_arity(iface: &str) -> Option<u8> {
    let (_, m) = meta_for_iface(iface)?;
    Some(m.ctor_min_arity)
}

/// Returns the compiled `[Unscopable]` member name spans declared or mixed into `iface`.
pub(crate) fn unscopable_spans_for_iface(iface: &str) -> &'static [StrSpan] {
    let Some((_, m)) = meta_for_iface(iface) else {
        return &[];
    };
    let start = m.unscopable_off as usize;
    let end = start + usize::from(m.unscopable_len);
    WEBIDL_UNSCOPABLE_POOL.get(start..end).unwrap_or(&[])
}

/// Returns true if `iface` (own interface only) declares `prop` as an accessor, method, or const.
pub(crate) fn is_webidl_member_for_iface(iface: &str, prop: &str) -> bool {
    let Some((idx, m)) = meta_for_iface(iface) else {
        return false;
    };
    let a_start = m.attr_off as usize;
    let a_end = a_start + usize::from(m.attr_len);
    if WEBIDL_ALL_IFACE_ACCESSORS[a_start..a_end]
        .iter()
        .any(|&(_, span, _)| pool_str(span) == prop)
    {
        return true;
    }
    let m_start = m.method_off as usize;
    let m_end = m_start + usize::from(m.method_len);
    if WEBIDL_METHODS[m_start..m_end]
        .iter()
        .any(|&(_, span)| pool_str(span) == prop)
    {
        return true;
    }
    let c_start = m.const_off as usize;
    let c_end = c_start + usize::from(m.const_len);
    if WEBIDL_CONST_ROWS[c_start..c_end]
        .iter()
        .any(|&(_, span, _)| pool_str(span) == prop)
    {
        return true;
    }
    let s_start = WEBIDL_STATIC_METHODS.partition_point(|&(i, _)| usize::from(i) < idx);
    WEBIDL_STATIC_METHODS[s_start..]
        .iter()
        .take_while(|&&(i, _)| usize::from(i) == idx)
        .any(|&(_, span)| pool_str(span) == prop)
}

/// WebIDL Sec. 3.7.4 receiver brand/nullability check driven by `WEBIDL_META_TABLE`.
/// `[Global]` interfaces coerce `null`/`undefined` to `Window`; non-`[Global]` interfaces
/// reject nullish or wrong-brand receivers with `ReceiverCheck::TypeError`.
pub(crate) fn webidl_check_receiver(
    vm: &RegVm,
    iface: &str,
    this_val: JsWord,
    doc: Option<&Document>,
) -> ReceiverCheck {
    let norm = norm_iface_name(iface);
    let Some((_, _)) = meta_for_iface(norm) else {
        return ReceiverCheck::Ok(this_val);
    };
    if this_val.is_nullish() {
        if is_global_iface(norm) {
            return ReceiverCheck::Ok(JsWord::from_host(HostBuiltin::Window));
        }
        return ReceiverCheck::TypeError(format!(
            "Illegal invocation: {norm} operation called on null or undefined"
        ));
    }
    let recv_iface = recv_webidl_iface(vm, this_val, doc);
    if recv_iface.is_empty() || !dag_inherits(&recv_iface, norm) {
        return ReceiverCheck::TypeError(format!(
            "Illegal invocation: expected {norm}, got {}",
            if recv_iface.is_empty() { "non-platform object" } else { &recv_iface }
        ));
    }
    ReceiverCheck::Ok(this_val)
}

/// Registers `[LegacyWindowAlias=...]` global aliases from `WEBIDL_META_TABLE` and
/// `WEBIDL_ALIAS_POOL`, pointing to the same constructor `JsWord` without allocating extra
/// classes or objects.
pub(crate) fn install_legacy_window_aliases(vm: &mut RegVm) {
    for meta in WEBIDL_META_TABLE {
        if meta.alias_len == 0 {
            continue;
        }
        let base_name = pool_str(meta.iface);
        let Some(base_word) = vm.syms.get(base_name).and_then(|s| vm.globals.get(&s).copied())
        else {
            continue;
        };
        let start = meta.alias_off as usize;
        let end = start + usize::from(meta.alias_len);
        for &span in WEBIDL_ALIAS_POOL.get(start..end).unwrap_or(&[]) {
            let alias = pool_str(span);
            let asym = vm.syms.intern(alias);
            vm.globals.entry(asym).or_insert(base_word);
        }
    }
}
