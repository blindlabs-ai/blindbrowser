//! Fail-closed WebIDL inheritance DAG, partial-merge, mixin, and type resolution validator.

use super::ast::{
    AttrDef, BodyMembers, IfaceDef, MixinDef, OpDef, ParsedIdl, ReflectKind, TypeSpec,
    WebIdlArgKind,
};
use std::collections::{BTreeMap, BTreeSet};

pub struct OpSigEntry {
    pub iface_name: String,
    pub op: OpDef,
}

pub struct ValidatedWebIdl {
    pub interfaces: Vec<IfaceDef>,
    pub iface_map: BTreeMap<String, usize>,
    pub mixin_map: BTreeMap<String, MixinDef>,
    pub reflect_entries: Vec<(String, String, String, ReflectKind)>,
    pub op_sigs: Vec<OpSigEntry>,
}

fn is_feature_probe_trap_iface(name: &str) -> bool {
    matches!(
        name,
        "Worker"
            | "SharedWorker"
            | "WorkerGlobalScope"
            | "DedicatedWorkerGlobalScope"
            | "SharedWorkerGlobalScope"
            | "WorkerNavigator"
            | "WorkerLocation"
    )
}

fn is_known_external_ref(name: &str) -> bool {
    matches!(
        name,
        "ARIAMixin" | "AudioWorkletGlobalScope" | "CSSPseudoElement" | "MathMLElement"
    )
}

fn dedup_ops(ops: &mut Vec<OpDef>) {
    let mut seen = BTreeSet::new();
    ops.retain(|o| !o.is_ctor && !o.is_static && seen.insert(o.name.clone()));
}

fn merge_attrs(dst: &mut Vec<AttrDef>, src: &[AttrDef]) {
    for a in src {
        if let Some(existing) = dst.iter_mut().find(|x| x.name == a.name) {
            if a.writable {
                existing.writable = true;
            }
            existing.is_unscopable |= a.is_unscopable;
            existing.is_same_object |= a.is_same_object;
            if existing.put_forwards.is_none() && a.put_forwards.is_some() {
                existing.put_forwards = a.put_forwards.clone();
            }
            if existing.reflect.is_none() && a.reflect.is_some() {
                existing.reflect = a.reflect.clone();
            }
        } else {
            dst.push(a.clone());
        }
    }
}

fn classify_type(
    ty: &TypeSpec,
    parsed: &ParsedIdl,
    iface_map: &BTreeMap<String, usize>,
    depth: u8,
) -> WebIdlArgKind {
    if ty.is_union {
        return WebIdlArgKind::Union;
    }
    if ty.is_sequence || ty.is_frozen_array || ty.is_observable_array {
        return WebIdlArgKind::Sequence;
    }
    if ty.is_record {
        return WebIdlArgKind::Record;
    }
    if ty.is_promise {
        return WebIdlArgKind::Promise;
    }
    match ty.raw_name.as_str() {
        "undefined" | "void" => WebIdlArgKind::Undefined,
        "any" => WebIdlArgKind::Any,
        "boolean" => WebIdlArgKind::Boolean,
        "byte" | "octet" | "short" | "long" | "long long" => WebIdlArgKind::Long,
        "unsigned short" | "unsigned long" | "unsigned long long" => WebIdlArgKind::ULong,
        "float" | "unrestricted float" | "double" | "unrestricted double" => {
            WebIdlArgKind::Double
        }
        "DOMString" => WebIdlArgKind::DomString,
        "USVString" => WebIdlArgKind::UsvString,
        "ByteString" => WebIdlArgKind::ByteString,
        "object" => WebIdlArgKind::Object,
        "BufferSource" | "ArrayBufferView" | "ArrayBuffer" | "SharedArrayBuffer" => {
            WebIdlArgKind::BufferSource
        }
        other => {
            if depth < 8 {
                if let Some(aliased) = parsed.typedefs.get(other) {
                    return classify_type(aliased, parsed, iface_map, depth + 1);
                }
            }
            if parsed.enums.contains(other) {
                WebIdlArgKind::Enum
            } else if parsed.dictionaries.contains(other) {
                WebIdlArgKind::Dictionary
            } else if parsed.callbacks.contains(other) {
                WebIdlArgKind::Callback
            } else if iface_map.contains_key(other) {
                WebIdlArgKind::Interface
            } else {
                WebIdlArgKind::Any
            }
        }
    }
}

fn resolve_body_types(
    body: &mut BodyMembers,
    parsed: &ParsedIdl,
    iface_map: &BTreeMap<String, usize>,
) {
    for attr in &mut body.attrs {
        attr.arg_kind = classify_type(&attr.type_spec, parsed, iface_map, 0);
    }
    for op in &mut body.ops {
        op.ret_kind = classify_type(&op.ret_type, parsed, iface_map, 0);
        for arg in &mut op.args {
            arg.kind = classify_type(&arg.type_spec, parsed, iface_map, 0);
        }
    }
}

pub fn validate(mut parsed: ParsedIdl) -> ValidatedWebIdl {
    let mut interfaces = Vec::new();
    let mut iface_map: BTreeMap<String, usize> = BTreeMap::new();
    for iface in std::mem::take(&mut parsed.interfaces) {
        if iface_map.contains_key(&iface.name) {
            panic!(
                "{}:{}:{}: duplicate interface '{}'",
                iface.loc.file, iface.loc.line, iface.loc.col, iface.name
            );
        }
        let idx = interfaces.len();
        iface_map.insert(iface.name.clone(), idx);
        interfaces.push(iface);
    }

    let mut mixin_map: BTreeMap<String, MixinDef> = BTreeMap::new();
    for mixin in std::mem::take(&mut parsed.mixins) {
        if mixin_map.contains_key(&mixin.name) {
            panic!(
                "{}:{}:{}: duplicate interface mixin '{}'",
                mixin.loc.file, mixin.loc.line, mixin.loc.col, mixin.name
            );
        }
        mixin_map.insert(mixin.name.clone(), mixin);
    }

    let mut namespaces = Vec::new();
    let mut ns_map: BTreeMap<String, usize> = BTreeMap::new();
    for ns in std::mem::take(&mut parsed.namespaces) {
        if ns_map.contains_key(&ns.name) {
            panic!(
                "{}:{}:{}: duplicate namespace '{}'",
                ns.loc.file, ns.loc.line, ns.loc.col, ns.name
            );
        }
        let idx = namespaces.len();
        ns_map.insert(ns.name.clone(), idx);
        namespaces.push(ns);
    }

    for part in std::mem::take(&mut parsed.partial_interfaces) {
        if let Some(&idx) = iface_map.get(&part.name) {
            interfaces[idx].is_global |= part.is_global;
            interfaces[idx].is_value_iterable |= part.members.is_value_iterable;
            interfaces[idx].legacy_aliases.extend(part.legacy_aliases);
            interfaces[idx].members.extend_from(part.members);
        } else if !is_known_external_ref(&part.name) {
            panic!(
                "{}:{}:{}: partial interface '{}' has no base",
                part.loc.file, part.loc.line, part.loc.col, part.name
            );
        }
    }

    for (name, body, loc) in std::mem::take(&mut parsed.partial_mixins) {
        let Some(m) = mixin_map.get_mut(&name) else {
            panic!("{}:{}:{}: partial mixin '{name}' has no base", loc.file, loc.line, loc.col);
        };
        m.members.extend_from(body);
    }

    for (name, body, loc) in std::mem::take(&mut parsed.partial_namespaces) {
        let Some(&idx) = ns_map.get(&name) else {
            panic!("{}:{}:{}: partial namespace '{name}' has no base", loc.file, loc.line, loc.col);
        };
        namespaces[idx].members.extend_from(body);
    }

    for inc in &parsed.includes {
        if is_known_external_ref(&inc.target) || is_known_external_ref(&inc.mixin) {
            continue;
        }
        let Some(&idx) = iface_map.get(&inc.target) else {
            panic!(
                "{}:{}:{}: unknown target interface '{}' in includes",
                inc.loc.file, inc.loc.line, inc.loc.col, inc.target
            );
        };
        let Some(mixin) = mixin_map.get(&inc.mixin) else {
            panic!(
                "{}:{}:{}: unknown mixin '{}' in includes",
                inc.loc.file, inc.loc.line, inc.loc.col, inc.mixin
            );
        };
        interfaces[idx].is_value_iterable |= mixin.members.is_value_iterable;
        interfaces[idx].members.consts.extend(mixin.members.consts.iter().cloned());
        merge_attrs(&mut interfaces[idx].members.attrs, &mixin.members.attrs);
        interfaces[idx].members.ops.extend(mixin.members.ops.iter().cloned());
    }

    for iface in &interfaces {
        if let Some(parent) = &iface.parent {
            if !iface_map.contains_key(parent) {
                panic!(
                    "{}:{}:{}: interface '{}' inherits unknown parent '{parent}'",
                    iface.loc.file, iface.loc.line, iface.loc.col, iface.name
                );
            }
        }
    }

    let n = interfaces.len();
    let mut color = vec![0u8; n];
    for start in 0..n {
        if color[start] == 2 {
            continue;
        }
        let mut path = Vec::new();
        let mut cur = Some(start);
        while let Some(idx) = cur {
            if color[idx] == 2 {
                break;
            }
            if color[idx] == 1 {
                panic!(
                    "{}:{}:{}: WebIDL inheritance cycle involving '{}'",
                    interfaces[idx].loc.file,
                    interfaces[idx].loc.line,
                    interfaces[idx].loc.col,
                    interfaces[idx].name
                );
            }
            color[idx] = 1;
            path.push(idx);
            cur = interfaces[idx].parent.as_ref().and_then(|p| iface_map.get(p).copied());
        }
        for idx in path {
            color[idx] = 2;
        }
    }

    for iface in &mut interfaces {
        resolve_body_types(&mut iface.members, &parsed, &iface_map);
    }
    for ns in &mut namespaces {
        resolve_body_types(&mut ns.members, &parsed, &iface_map);
    }
    for m in mixin_map.values_mut() {
        resolve_body_types(&mut m.members, &parsed, &iface_map);
    }

    interfaces.retain(|i| !is_feature_probe_trap_iface(&i.name));
    iface_map.clear();
    for (idx, iface) in interfaces.iter().enumerate() {
        iface_map.insert(iface.name.clone(), idx);
    }

    let mut op_sigs = Vec::new();
    let mut seen_sigs: BTreeSet<(
        String,
        String,
        u8,
        Vec<WebIdlArgKind>,
        WebIdlArgKind,
        bool,
        bool,
    )> = BTreeSet::new();
    let mut reflect_entries = Vec::new();

    for iface in &mut interfaces {
        let mut ctor_min: Option<u8> = None;
        let mut unsc = BTreeSet::new();
        for a in &iface.members.attrs {
            if a.is_unscopable {
                unsc.insert(a.name.clone());
            }
        }
        for op in &iface.members.ops {
            if op.is_unscopable {
                unsc.insert(op.name.clone());
            }
            if op.is_ctor {
                ctor_min = Some(ctor_min.map_or(op.min_arity, |m| m.min(op.min_arity)));
            }
            let kinds: Vec<WebIdlArgKind> = op.args.iter().map(|a| a.kind).collect();
            let key = (
                iface.name.clone(),
                op.name.clone(),
                op.min_arity,
                kinds,
                op.ret_kind,
                op.is_static,
                op.is_ctor,
            );
            if seen_sigs.insert(key) {
                op_sigs.push(OpSigEntry { iface_name: iface.name.clone(), op: op.clone() });
            }
        }
        iface.has_ctor = ctor_min.is_some();
        iface.ctor_min_arity = ctor_min.unwrap_or(0);
        iface.unscopables = unsc.into_iter().collect();
        dedup_ops(&mut iface.members.ops);
        let mut deduped_attrs = Vec::new();
        merge_attrs(&mut deduped_attrs, &iface.members.attrs);
        iface.members.attrs = deduped_attrs;
        for attr in &iface.members.attrs {
            if let Some(spec) = &attr.reflect {
                reflect_entries.push((
                    iface.name.clone(),
                    attr.name.clone(),
                    spec.attr_name.clone(),
                    spec.kind,
                ));
            }
        }
    }

    ValidatedWebIdl {
        interfaces,
        iface_map,
        mixin_map,
        reflect_entries,
        op_sigs,
    }
}
