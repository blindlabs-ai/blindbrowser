//! Rust source code emitter for `$OUT_DIR/webidl_gen.rs`.
//! Emits zero-relocation `&'static [u8]` pools, integer lookup rows, and callable wrappers.

use super::ast::ReflectKind;
use super::validate::ValidatedWebIdl;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write;

struct StrPool {
    bytes: Vec<u8>,
    index: BTreeMap<String, (u32, u16)>,
}

impl StrPool {
    fn new() -> Self {
        Self { bytes: Vec::new(), index: BTreeMap::new() }
    }

    fn intern(&mut self, s: &str) -> (u32, u16) {
        if let Some(&span) = self.index.get(s) {
            return span;
        }
        let off = u32::try_from(self.bytes.len()).expect("WEBIDL_STR_POOL > u32");
        let len = u16::try_from(s.len()).expect("WebIDL identifier > u16");
        self.bytes.extend_from_slice(s.as_bytes());
        self.index.insert(s.to_string(), (off, len));
        (off, len)
    }
}

fn fmt_slice<T>(
    out: &mut String,
    name: &str,
    ty: &str,
    items: &[T],
    fmt_item: impl Fn(&T) -> String,
) {
    let _ = writeln!(out, "pub static {name}: &[{ty}] = &[");
    for item in items {
        let _ = writeln!(out, "    {},", fmt_item(item));
    }
    let _ = writeln!(out, "];\n");
}

fn emit_pool(pool: &StrPool, out: &mut String) {
    let s = std::str::from_utf8(&pool.bytes).expect("WEBIDL_STR_POOL must be valid UTF-8");
    assert!(s.is_ascii(), "WEBIDL_STR_POOL must be pure 7-bit ASCII");
    let _ = writeln!(out, "pub static WEBIDL_STR_POOL: &str = concat!(");
    for chunk in s.as_bytes().chunks(80) {
        let piece = std::str::from_utf8(chunk).expect("ASCII chunk");
        let _ = writeln!(out, "    {piece:?},");
    }
    let _ = writeln!(out, ");\n");
}

fn span_bytes(pool: &StrPool, (off, len): (u32, u16)) -> &[u8] {
    let start = off as usize;
    &pool.bytes[start..start + usize::from(len)]
}

fn sort_by_iface_name<T>(rows: &mut [T], pool: &StrPool, key: impl Fn(&T) -> (u16, (u32, u16))) {
    rows.sort_by(|a, b| {
        let (ia, sa) = key(a);
        let (ib, sb) = key(b);
        ia.cmp(&ib).then_with(|| span_bytes(pool, sa).cmp(span_bytes(pool, sb)))
    });
}

fn emit_zero_reloc_tables(v: &ValidatedWebIdl, pool: &mut StrPool, out: &mut String) {
    let mut dag_rows = Vec::with_capacity(v.interfaces.len());
    for iface in &v.interfaces {
        let span = pool.intern(&iface.name);
        let p_idx = iface
            .parent
            .as_ref()
            .and_then(|p| v.iface_map.get(p))
            .map_or(-1_i16, |&i| i as i16);
        dag_rows.push((span, p_idx));
    }
    fmt_slice(out, "WEBIDL_DAG_ROWS", "(StrSpan, i16)", &dag_rows, |&((off, len), p)| {
        format!("(StrSpan {{ off: {off}, len: {len} }}, {p})")
    });
    let mut iface_by_name: Vec<u16> = (0..dag_rows.len() as u16).collect();
    iface_by_name.sort_by(|&a, &b| {
        span_bytes(pool, dag_rows[usize::from(a)].0)
            .cmp(span_bytes(pool, dag_rows[usize::from(b)].0))
    });
    fmt_slice(out, "WEBIDL_IFACE_BY_NAME", "u16", &iface_by_name, |&idx| idx.to_string());

    let mut const_rows = Vec::new();
    for (idx, iface) in v.interfaces.iter().enumerate() {
        for c in &iface.members.consts {
            const_rows.push((idx as u16, pool.intern(&c.name), c.value));
        }
    }
    sort_by_iface_name(&mut const_rows, pool, |&(idx, sp, _)| (idx, sp));
    fmt_slice(
        out,
        "WEBIDL_CONST_ROWS",
        "(u16, StrSpan, i64)",
        &const_rows,
        |&(idx, (off, len), val)| {
            format!("({idx}, StrSpan {{ off: {off}, len: {len} }}, {val}_i64)")
        },
    );

    let mut reflect_rows = Vec::new();
    for (iface, prop, attr, kind) in &v.reflect_entries {
        if let Some(&idx) = v.iface_map.get(iface) {
            reflect_rows.push((idx as u16, pool.intern(prop), pool.intern(attr), *kind));
        }
    }
    sort_by_iface_name(&mut reflect_rows, pool, |&(idx, sp, _, _)| (idx, sp));
    fmt_slice(
        out,
        "WEBIDL_REFLECT_ROWS",
        "(u16, StrSpan, StrSpan, ReflectKind)",
        &reflect_rows,
        |&(idx, (po, pl), (ao, al), kind)| {
            let ks = match kind {
                ReflectKind::String => "ReflectKind::String".to_string(),
                ReflectKind::Boolean => "ReflectKind::Boolean".to_string(),
                ReflectKind::Long(d) => format!("ReflectKind::Long({d})"),
                ReflectKind::ULong(d) => format!("ReflectKind::ULong({d})"),
                ReflectKind::Url => "ReflectKind::Url".to_string(),
            };
            format!(
                "({idx}, StrSpan {{ off: {po}, len: {pl} }}, \
                 StrSpan {{ off: {ao}, len: {al} }}, {ks})"
            )
        },
    );

    let mut arg_pool = Vec::new();
    let mut sig_rows = Vec::new();
    for entry in &v.op_sigs {
        let Some(&idx) = v.iface_map.get(&entry.iface_name) else {
            continue;
        };
        let m_span = pool.intern(&entry.op.name);
        let a_off = arg_pool.len() as u32;
        let a_len = entry.op.args.len() as u16;
        for arg in &entry.op.args {
            arg_pool.push(arg.kind);
        }
        sig_rows.push((
            idx as u16,
            m_span,
            entry.op.min_arity,
            a_off,
            a_len,
            entry.op.ret_kind,
            entry.op.is_static,
            entry.op.is_ctor,
        ));
    }
    sort_by_iface_name(&mut sig_rows, pool, |&(idx, sp, _, _, _, _, _, _)| (idx, sp));
    fmt_slice(out, "WEBIDL_ARG_KINDS_POOL", "WebIdlArgKind", &arg_pool, |k| {
        k.rs_ident().to_string()
    });
    fmt_slice(
        out,
        "WEBIDL_OP_SIGS",
        "WebIdlOpSig",
        &sig_rows,
        |&(idx, (mo, ml), min_a, a_off, a_len, ret_k, is_s, is_c)| {
            format!(
                "WebIdlOpSig {{ iface_idx: {idx}, method: StrSpan {{ off: {mo}, len: {ml} }}, \
                 min_arity: {min_a}, args_off: {a_off}, args_len: {a_len}, \
                 ret_kind: {}, is_static: {is_s}, is_ctor: {is_c} }}",
                ret_k.rs_ident()
            )
        },
    );

    let mut all_accessor_rows = Vec::new();
    for (idx, iface) in v.interfaces.iter().enumerate() {
        for a in &iface.members.attrs {
            let has_setter = a.writable || a.put_forwards.is_some();
            all_accessor_rows.push((idx as u16, pool.intern(&a.name), has_setter));
        }
    }
    sort_by_iface_name(&mut all_accessor_rows, pool, |&(idx, sp, _)| (idx, sp));
    fmt_slice(
        out,
        "WEBIDL_ALL_IFACE_ACCESSORS",
        "(u16, StrSpan, bool)",
        &all_accessor_rows,
        |&(idx, (off, len), writable)| {
            format!("({idx}, StrSpan {{ off: {off}, len: {len} }}, {writable})")
        },
    );

    let mut method_rows = Vec::new();
    for (idx, iface) in v.interfaces.iter().enumerate() {
        for op in &iface.members.ops {
            method_rows.push((idx as u16, pool.intern(&op.name)));
        }
    }
    sort_by_iface_name(&mut method_rows, pool, |&(idx, sp)| (idx, sp));
    fmt_slice(
        out,
        "WEBIDL_METHODS",
        "(u16, StrSpan)",
        &method_rows,
        |&(idx, (off, len))| format!("({idx}, StrSpan {{ off: {off}, len: {len} }})"),
    );

    let mut static_rows = Vec::new();
    let mut seen_static = BTreeSet::new();
    for entry in &v.op_sigs {
        if !entry.op.is_static {
            continue;
        }
        let Some(&idx) = v.iface_map.get(&entry.iface_name) else {
            continue;
        };
        if seen_static.insert((idx, entry.op.name.as_str())) {
            static_rows.push((idx as u16, pool.intern(&entry.op.name)));
        }
    }
    sort_by_iface_name(&mut static_rows, pool, |&(idx, sp)| (idx, sp));
    fmt_slice(
        out,
        "WEBIDL_STATIC_METHODS",
        "(u16, StrSpan)",
        &static_rows,
        |&(idx, (off, len))| format!("({idx}, StrSpan {{ off: {off}, len: {len} }})"),
    );

    let mut put_forwards_rows = Vec::new();
    let mut same_obj_rows = Vec::new();
    for (idx, iface) in v.interfaces.iter().enumerate() {
        for a in &iface.members.attrs {
            if let Some(target) = &a.put_forwards {
                put_forwards_rows.push((
                    idx as u16,
                    pool.intern(&a.name),
                    pool.intern(target),
                ));
            }
            if a.is_same_object {
                same_obj_rows.push((idx as u16, pool.intern(&a.name)));
            }
        }
    }
    sort_by_iface_name(&mut put_forwards_rows, pool, |&(idx, sp, _)| (idx, sp));
    sort_by_iface_name(&mut same_obj_rows, pool, |&(idx, sp)| (idx, sp));
    fmt_slice(
        out,
        "WEBIDL_PUT_FORWARDS",
        "(u16, StrSpan, StrSpan)",
        &put_forwards_rows,
        |&(idx, (po, pl), (to, tl))| {
            format!(
                "({idx}, StrSpan {{ off: {po}, len: {pl} }}, \
                 StrSpan {{ off: {to}, len: {tl} }})"
            )
        },
    );
    fmt_slice(
        out,
        "WEBIDL_SAME_OBJECT",
        "(u16, StrSpan)",
        &same_obj_rows,
        |&(idx, (off, len))| format!("({idx}, StrSpan {{ off: {off}, len: {len} }})"),
    );

    let value_iter_rows: Vec<u16> = v
        .interfaces
        .iter()
        .enumerate()
        .filter(|(_, i)| i.is_value_iterable)
        .map(|(idx, _)| idx as u16)
        .collect();
    fmt_slice(
        out,
        "WEBIDL_VALUE_ITERABLES",
        "u16",
        &value_iter_rows,
        |&idx| idx.to_string(),
    );

    let mut unscopable_pool = Vec::new();
    let mut alias_pool = Vec::new();
    let mut meta_rows = Vec::with_capacity(v.interfaces.len());
    let mut c_off = 0u32;
    let mut a_off = 0u32;
    let mut m_off = 0u32;
    for iface in &v.interfaces {
        let span = pool.intern(&iface.name);
        let p_idx = iface
            .parent
            .as_ref()
            .and_then(|p| v.iface_map.get(p))
            .map_or(-1_i16, |&i| i as i16);
        let c_len = iface.members.consts.len() as u16;
        let a_len = iface.members.attrs.len() as u16;
        let m_len = iface.members.ops.len() as u16;
        let u_off = unscopable_pool.len() as u32;
        for u in &iface.unscopables {
            unscopable_pool.push(pool.intern(u));
        }
        let u_len = iface.unscopables.len() as u16;
        let al_off = alias_pool.len() as u32;
        for al in &iface.legacy_aliases {
            alias_pool.push(pool.intern(al));
        }
        let al_len = iface.legacy_aliases.len() as u16;
        meta_rows.push((
            span,
            p_idx,
            iface.is_global,
            iface.has_ctor,
            iface.ctor_min_arity,
            c_off,
            c_len,
            a_off,
            a_len,
            m_off,
            m_len,
            u_off,
            u_len,
            al_off,
            al_len,
        ));
        c_off += u32::from(c_len);
        a_off += u32::from(a_len);
        m_off += u32::from(m_len);
    }
    fmt_slice(
        out,
        "WEBIDL_UNSCOPABLE_POOL",
        "StrSpan",
        &unscopable_pool,
        |&(off, len)| format!("StrSpan {{ off: {off}, len: {len} }}"),
    );
    fmt_slice(
        out,
        "WEBIDL_ALIAS_POOL",
        "StrSpan",
        &alias_pool,
        |&(off, len)| format!("StrSpan {{ off: {off}, len: {len} }}"),
    );
    fmt_slice(
        out,
        "WEBIDL_META_TABLE",
        "WebIdlIfaceMeta",
        &meta_rows,
        |&(
            (off, len),
            p_idx,
            is_global,
            has_ctor,
            ctor_min_arity,
            c_off,
            c_len,
            a_off,
            a_len,
            m_off,
            m_len,
            u_off,
            u_len,
            al_off,
            al_len,
        )| {
            format!(
                "WebIdlIfaceMeta {{ iface: StrSpan {{ off: {off}, len: {len} }}, \
                 parent_idx: {p_idx}, is_global: {is_global}, has_ctor: {has_ctor}, \
                 ctor_min_arity: {ctor_min_arity}, const_off: {c_off}, const_len: {c_len}, \
                 attr_off: {a_off}, attr_len: {a_len}, method_off: {m_off}, method_len: {m_len}, \
                 unscopable_off: {u_off}, unscopable_len: {u_len}, \
                 alias_off: {al_off}, alias_len: {al_len} }}"
            )
        },
    );
}

fn emit_compat_tables(v: &ValidatedWebIdl, out: &mut String) {
    fmt_slice(out, "WEBIDL_DAG", "(&str, Option<&str>)", &v.interfaces, |iface| {
        match &iface.parent {
            Some(p) => format!("({:?}, Some({p:?}))", iface.name),
            None => format!("({:?}, None)", iface.name),
        }
    });

    let with_consts: Vec<_> =
        v.interfaces.iter().filter(|i| !i.members.consts.is_empty()).collect();
    let _ = writeln!(out, "pub static WEBIDL_CONSTANTS: &[(&str, &[(&str, i64)])] = &[");
    for iface in with_consts {
        let _ = writeln!(out, "    ({:?}, &[", iface.name);
        for c in &iface.members.consts {
            let _ = writeln!(out, "        ({:?}, {}_i64),", c.name, c.value);
        }
        let _ = writeln!(out, "    ]),");
    }
    let _ = writeln!(out, "];\n");

    let is_dom_compat = |iface_name: &str| -> bool {
        if iface_name == "URL" {
            return true;
        }
        let mut cur = Some(iface_name);
        for _ in 0..16 {
            let Some(name) = cur else { break };
            if name == "Node" {
                return true;
            }
            cur = v.iface_map.get(name).and_then(|&i| v.interfaces[i].parent.as_deref());
        }
        false
    };

    let _ = writeln!(out, "pub static DOM_IFACE_ACCESSORS: &[(&str, &[(&str, bool)])] = &[");
    for iface in &v.interfaces {
        if iface.members.attrs.is_empty() || !is_dom_compat(&iface.name) {
            continue;
        }
        let _ = writeln!(out, "    ({:?}, &[", iface.name);
        for a in &iface.members.attrs {
            let _ = writeln!(out, "        ({:?}, {}),", a.name, a.writable);
        }
        let _ = writeln!(out, "    ]),");
    }
    let _ = writeln!(out, "];\n");
}

fn emit_compat_slices(v: &ValidatedWebIdl, out: &mut String) {
    let iface_ops = |name: &str| -> Vec<&str> {
        let mut seen = BTreeSet::new();
        let mut ops = Vec::new();
        if let Some(&idx) = v.iface_map.get(name) {
            for op in &v.interfaces[idx].members.ops {
                if seen.insert(op.name.as_str()) {
                    ops.push(op.name.as_str());
                }
            }
        }
        ops
    };
    let mixin_ops = |name: &str| -> Vec<&str> {
        v.mixin_map
            .get(name)
            .map(|m| m.members.ops.iter().map(|o| o.name.as_str()).collect())
            .unwrap_or_default()
    };
    let mixin_attrs = |name: &str| -> Vec<(&str, bool)> {
        v.mixin_map
            .get(name)
            .map(|m| m.members.attrs.iter().map(|a| (a.name.as_str(), a.writable)).collect())
            .unwrap_or_default()
    };

    for (name, items) in [
        ("MIXIN_EVENT_TARGET", iface_ops("EventTarget")),
        ("MIXIN_PARENT_NODE", mixin_ops("ParentNode")),
        ("MIXIN_CHILD_NODE", mixin_ops("ChildNode")),
        ("MIXIN_DOCUMENT_OR_SHADOW_ROOT", mixin_ops("DocumentOrShadowRoot")),
        ("MIXIN_URL_UTILS", mixin_ops("URLUtils")),
        ("METHODS_ELEMENT_FULL", iface_ops("Element")),
        ("METHODS_DOCUMENT_FULL", iface_ops("Document")),
        ("METHODS_DOC_FRAGMENT", iface_ops("DocumentFragment")),
        ("METHODS_SHADOW_ROOT_FULL", iface_ops("ShadowRoot")),
        ("METHODS_DOCUMENT_TYPE", iface_ops("DocumentType")),
        ("METHODS_CHARACTER_DATA_FULL", iface_ops("CharacterData")),
        ("METHODS_URL_UTILS", mixin_ops("URLUtils")),
    ] {
        fmt_slice(out, name, "&str", &items, |s| format!("{s:?}"));
    }

    for (name, items) in [
        ("MIXIN_NON_DOCUMENT_TYPE_CHILD_NODE", mixin_attrs("NonDocumentTypeChildNode")),
        ("MIXIN_DOC_OR_SHADOW_ACCESSORS", mixin_attrs("DocumentOrShadowRoot")),
        ("MIXIN_URL_UTILS_ACCESSORS", mixin_attrs("URLUtils")),
        ("MIXIN_PARENT_NODE_ACCESSORS", mixin_attrs("ParentNode")),
    ] {
        fmt_slice(out, name, "(&str, bool)", &items, |&(p, w)| format!("({p:?}, {w})"));
    }
}

fn emit_generated_wrappers(out: &mut String) {
    out.push_str(
        r#"
pub fn webidl_check_brand(recv_iface: &str, target_iface: &str) -> Result<(), JsTrap> {
    if dag_inherits(recv_iface, target_iface) {
        return Ok(());
    }
    Err(JsTrap::TypeError(format!(
        "Illegal invocation: expected {target_iface}, got {recv_iface}"
    )))
}

pub fn webidl_op_sig(iface: &str, method: &str) -> Option<&'static WebIdlOpSig> {
    let needle = method.as_bytes();
    let mut cur = find_iface_idx(iface);
    for _ in 0..16 {
        let idx = cur?;
        if let Some(sig) = op_sigs_for(idx, needle).first() {
            return Some(sig);
        }
        let p = WEBIDL_DAG_ROWS[idx].1;
        cur = if p >= 0 { Some(p as usize) } else { None };
    }
    None
}

pub fn webidl_ctor_sig(iface: &str) -> Option<&'static WebIdlOpSig> {
    let idx = find_iface_idx(iface)?;
    let lo = WEBIDL_OP_SIGS.partition_point(|s| usize::from(s.iface_idx) < idx);
    let hi = lo + WEBIDL_OP_SIGS[lo..].partition_point(|s| usize::from(s.iface_idx) == idx);
    WEBIDL_OP_SIGS[lo..hi].iter().find(|s| s.is_ctor)
}

pub fn webidl_coerce_arg(
    kind: WebIdlArgKind,
    val: JsWord,
    vm: &mut RegVm,
    doc: Option<&mut Document>,
) -> Result<WebIdlCoercedVal, JsTrap> {
    match kind {
        WebIdlArgKind::Undefined => Ok(WebIdlCoercedVal::Undefined),
        WebIdlArgKind::Boolean => Ok(WebIdlCoercedVal::Bool(
            super::webidl_coerce::to_webidl_boolean(vm, val),
        )),
        WebIdlArgKind::Long => Ok(WebIdlCoercedVal::Long(
            super::webidl_coerce::to_webidl_long(vm, val)?,
        )),
        WebIdlArgKind::ULong => Ok(WebIdlCoercedVal::ULong(
            super::webidl_coerce::to_webidl_ulong(vm, val)?,
        )),
        WebIdlArgKind::Double => Ok(WebIdlCoercedVal::Double(
            super::webidl_coerce::to_webidl_double(vm, val)?,
        )),
        WebIdlArgKind::DomString | WebIdlArgKind::Enum => Ok(WebIdlCoercedVal::Str(
            super::webidl_coerce::to_dom_string(vm, val, doc)?,
        )),
        WebIdlArgKind::UsvString => Ok(WebIdlCoercedVal::Str(
            super::webidl_coerce::to_usv_string(vm, val, doc)?,
        )),
        WebIdlArgKind::ByteString => Ok(WebIdlCoercedVal::Str(
            super::webidl_coerce::to_byte_string(vm, val, doc)?,
        )),
        _ => Ok(WebIdlCoercedVal::Word(val)),
    }
}

pub fn webidl_call_arity_and_coerce(
    iface: &str,
    method: &str,
    args: &[JsWord],
    vm: &mut RegVm,
    mut doc: Option<&mut Document>,
) -> Result<Vec<WebIdlCoercedVal>, JsTrap> {
    let needle = method.as_bytes();
    let mut cur = find_iface_idx(iface);
    let mut matched: Option<&'static [WebIdlOpSig]> = None;
    for _ in 0..16 {
        let Some(idx) = cur else {
            break;
        };
        let list = op_sigs_for(idx, needle);
        if !list.is_empty() {
            matched = Some(list);
            break;
        }
        let p = WEBIDL_DAG_ROWS[idx].1;
        cur = if p >= 0 { Some(p as usize) } else { None };
    }
    let Some(sigs) = matched else {
        return Err(JsTrap::TypeError(format!(
            "Unknown WebIDL operation '{iface}.{method}'"
        )));
    };
    let min_req = sigs.iter().map(|s| s.min_arity).min().unwrap_or(0);
    if args.len() < usize::from(min_req) {
        return Err(JsTrap::TypeError(format!(
            "Failed to execute '{method}' on '{iface}': {min_req} argument required, \
             but only {} present.",
            args.len()
        )));
    }
    let sig = sigs
        .iter()
        .filter(|s| args.len() >= usize::from(s.min_arity))
        .max_by_key(|s| (usize::from(s.args_len) >= args.len(), s.args_len))
        .unwrap_or(&sigs[0]);
    let kinds = sig.arg_kinds();
    let mut out = Vec::with_capacity(args.len());
    for (i, &w) in args.iter().enumerate() {
        let kind = kinds
            .get(i)
            .copied()
            .or_else(|| kinds.last().copied())
            .unwrap_or(WebIdlArgKind::Any);
        out.push(webidl_coerce_arg(kind, w, vm, doc.as_deref_mut())?);
    }
    Ok(out)
}

pub fn webidl_call_validate_args(
    iface: &str,
    method: &str,
    args: &[JsWord],
    vm: &mut RegVm,
) -> Result<Vec<WebIdlCoercedVal>, JsTrap> {
    webidl_call_arity_and_coerce(iface, method, args, vm, None)
}

pub fn webidl_call_reflect_get(
    vm: &mut RegVm,
    eid: u32,
    iface: &str,
    js_prop: &str,
    doc: Option<&Document>,
) -> Result<Option<JsWord>, JsTrap> {
    webidl_check_brand(iface, iface)?;
    Ok(super::webidl_reflect::reflect_get_word(vm, eid, iface, js_prop, doc))
}

pub fn webidl_call_reflect_set(
    vm: &mut RegVm,
    eid: u32,
    iface: &str,
    js_prop: &str,
    val: JsWord,
    doc: Option<&mut Document>,
) -> Result<bool, JsTrap> {
    webidl_check_brand(iface, iface)?;
    super::webidl_reflect::reflect_set_word(vm, eid, iface, js_prop, val, doc)
}
"#,
    );
}

pub fn emit(v: &ValidatedWebIdl) -> String {
    let mut out = String::with_capacity(128 * 1024);
    out.push_str("// @generated by build.rs from specs/webidl_upstream/*.idl -- DO NOT EDIT.\n\n");
    let mut pool = StrPool::new();
    emit_zero_reloc_tables(v, &mut pool, &mut out);
    emit_pool(&pool, &mut out);
    emit_compat_tables(v, &mut out);
    emit_compat_slices(v, &mut out);
    emit_generated_wrappers(&mut out);
    out
}
