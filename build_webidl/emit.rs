//! Rust source code emitter for $OUT_DIR/webidl_gen.rs.

use super::ast::ReflectKind;
use super::validate::ValidatedWebIdl;
use std::collections::BTreeSet;
use std::fmt::Write;

const LEGACY_ELEMENT_METHODS: &[&str] = &[
    "compareDocumentPosition",
    "setText",
    "getText",
    "setValue",
    "getValue",
    "setStyle",
];

fn fmt_str_slice(out: &mut String, name: &str, vis: &str, items: &[&str]) {
    let _ = writeln!(out, "{vis} const {name}: &[&str] = &[");
    for item in items {
        let _ = writeln!(out, "    {item:?},");
    }
    let _ = writeln!(out, "];");
}

fn fmt_attr_slice(out: &mut String, name: &str, vis: &str, items: &[(&str, bool)]) {
    let _ = writeln!(out, "{vis} const {name}: &[(&str, bool)] = &[");
    for &(prop, writable) in items {
        let _ = writeln!(out, "    ({prop:?}, {writable}),");
    }
    let _ = writeln!(out, "];");
}

fn collect_iface_ops<'a>(
    v: &'a ValidatedWebIdl,
    iface_name: &str,
    extra: &[&'a str],
) -> Vec<&'a str> {
    let mut seen = BTreeSet::new();
    let mut ops = Vec::new();
    if let Some(&idx) = v.iface_map.get(iface_name) {
        for op in &v.interfaces[idx].members.ops {
            if seen.insert(op.name.as_str()) {
                ops.push(op.name.as_str());
            }
        }
    }
    for &m in extra {
        if seen.insert(m) {
            ops.push(m);
        }
    }
    ops
}

fn emit_dag_and_constants(v: &ValidatedWebIdl, out: &mut String) {
    let _ = writeln!(out, "pub const WEBIDL_DAG: &[(&str, Option<&str>)] = &[");
    for iface in &v.interfaces {
        match &iface.parent {
            Some(p) => {
                let _ = writeln!(out, "    ({:?}, Some({p:?})),", iface.name);
            }
            None => {
                let _ = writeln!(out, "    ({:?}, None),", iface.name);
            }
        }
    }
    let _ = writeln!(out, "];\n");

    let _ = writeln!(out, "pub const WEBIDL_CONSTANTS: &[(&str, &[(&str, i64)])] = &[");
    for iface in &v.interfaces {
        if iface.members.consts.is_empty() {
            continue;
        }
        let _ = writeln!(out, "    ({:?}, &[", iface.name);
        for c in &iface.members.consts {
            let _ = writeln!(out, "        ({:?}, {}_i64),", c.name, c.value);
        }
        let _ = writeln!(out, "    ]),");
    }
    let _ = writeln!(out, "];\n");
}

fn is_dom_proto_compat(v: &ValidatedWebIdl, iface_name: &str) -> bool {
    if iface_name == "URL" {
        return true;
    }
    let mut cur = Some(iface_name);
    for _ in 0..16 {
        let Some(name) = cur else {
            break;
        };
        if name == "Node" {
            return true;
        }
        cur = v
            .iface_map
            .get(name)
            .and_then(|&idx| v.interfaces[idx].parent.as_deref());
    }
    false
}

fn emit_iface_attr_table(
    v: &ValidatedWebIdl,
    out: &mut String,
    const_name: &str,
    only_dom_compat: bool,
) {
    let _ = writeln!(out, "pub const {const_name}: &[(&str, &[(&str, bool)])] = &[");
    for iface in &v.interfaces {
        if iface.members.attrs.is_empty() {
            continue;
        }
        if only_dom_compat && !is_dom_proto_compat(v, &iface.name) {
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

fn emit_accessors_reflect_methods(v: &ValidatedWebIdl, out: &mut String) {
    emit_iface_attr_table(v, out, "DOM_IFACE_ACCESSORS", true);
    emit_iface_attr_table(v, out, "WEBIDL_ALL_IFACE_ACCESSORS", false);

    let _ = writeln!(
        out,
        "pub const WEBIDL_REFLECT_ATTRS: &[(&str, &str, &str, ReflectKind)] = &["
    );
    for (iface, prop, attr, kind) in &v.reflect_entries {
        let kind_expr = match kind {
            ReflectKind::String => "ReflectKind::String".to_string(),
            ReflectKind::Boolean => "ReflectKind::Boolean".to_string(),
            ReflectKind::Long(d) => format!("ReflectKind::Long({d})"),
            ReflectKind::ULong(d) => format!("ReflectKind::ULong({d})"),
            ReflectKind::Url => "ReflectKind::Url".to_string(),
        };
        let _ = writeln!(out, "    ({iface:?}, {prop:?}, {attr:?}, {kind_expr}),");
    }
    let _ = writeln!(out, "];\n");

    let _ = writeln!(out, "pub const WEBIDL_METHODS: &[(&str, &[&str])] = &[");
    for iface in &v.interfaces {
        if iface.members.ops.is_empty() {
            continue;
        }
        let _ = writeln!(out, "    ({:?}, &[", iface.name);
        for op in &iface.members.ops {
            let _ = writeln!(out, "        {:?},", op.name);
        }
        let _ = writeln!(out, "    ]),");
    }
    let _ = writeln!(out, "];\n");
}

fn emit_compat_slices(v: &ValidatedWebIdl, out: &mut String) {
    let et_ops = collect_iface_ops(v, "EventTarget", &[]);
    fmt_str_slice(out, "MIXIN_EVENT_TARGET", "pub", &et_ops);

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

    fmt_str_slice(out, "MIXIN_PARENT_NODE", "pub", &mixin_ops("ParentNode"));
    fmt_str_slice(out, "MIXIN_CHILD_NODE", "pub", &mixin_ops("ChildNode"));
    fmt_attr_slice(
        out,
        "MIXIN_NON_DOCUMENT_TYPE_CHILD_NODE",
        "pub",
        &mixin_attrs("NonDocumentTypeChildNode"),
    );
    fmt_str_slice(
        out,
        "MIXIN_DOCUMENT_OR_SHADOW_ROOT",
        "pub",
        &mixin_ops("DocumentOrShadowRoot"),
    );
    fmt_attr_slice(
        out,
        "MIXIN_DOC_OR_SHADOW_ACCESSORS",
        "pub",
        &mixin_attrs("DocumentOrShadowRoot"),
    );
    fmt_str_slice(out, "MIXIN_URL_UTILS", "pub", &mixin_ops("URLUtils"));
    fmt_attr_slice(out, "MIXIN_URL_UTILS_ACCESSORS", "pub", &mixin_attrs("URLUtils"));
    fmt_attr_slice(out, "MIXIN_PARENT_NODE_ACCESSORS", "pub", &mixin_attrs("ParentNode"));

    let elem_methods = collect_iface_ops(v, "Element", LEGACY_ELEMENT_METHODS);
    fmt_str_slice(out, "METHODS_ELEMENT_FULL", "pub", &elem_methods);
    fmt_str_slice(out, "METHODS_DOCUMENT_FULL", "pub", &collect_iface_ops(v, "Document", &[]));
    fmt_str_slice(
        out,
        "METHODS_DOC_FRAGMENT",
        "pub",
        &collect_iface_ops(v, "DocumentFragment", &[]),
    );
    let sr_extra = ["getElementById", "querySelector", "querySelectorAll"];
    fmt_str_slice(
        out,
        "METHODS_SHADOW_ROOT_FULL",
        "pub",
        &collect_iface_ops(v, "ShadowRoot", &sr_extra),
    );
    fmt_str_slice(
        out,
        "METHODS_DOCUMENT_TYPE",
        "pub",
        &collect_iface_ops(v, "DocumentType", &[]),
    );
    fmt_str_slice(
        out,
        "METHODS_CHARACTER_DATA_FULL",
        "pub",
        &collect_iface_ops(v, "CharacterData", &[]),
    );
    fmt_str_slice(out, "METHODS_URL_UTILS", "pub", &mixin_ops("URLUtils"));
}

pub fn emit(v: &ValidatedWebIdl) -> String {
    let mut out = String::with_capacity(64 * 1024);
    out.push_str("// @generated by build.rs from specs/webidl/*.idl -- DO NOT EDIT.\n\n");
    emit_dag_and_constants(v, &mut out);
    emit_accessors_reflect_methods(v, &mut out);
    emit_compat_slices(v, &mut out);
    out
}
