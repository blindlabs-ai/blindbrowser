//! Fail-closed WebIDL inheritance DAG, partial-merge, and mixin resolution validator.

use super::ast::{AttrDef, IfaceDef, MixinDef, ParsedIdl, ReflectKind};
use std::collections::{BTreeMap, BTreeSet};

pub struct ValidatedWebIdl {
    pub interfaces: Vec<IfaceDef>,
    pub iface_map: BTreeMap<String, usize>,
    pub mixin_map: BTreeMap<String, MixinDef>,
    pub reflect_entries: Vec<(String, String, String, ReflectKind)>,
}

fn dedup_ops(ops: &mut Vec<super::ast::OpDef>) {
    let mut seen = BTreeSet::new();
    ops.retain(|o| seen.insert(o.name.clone()));
}

fn merge_attrs(dst: &mut Vec<AttrDef>, src: &[AttrDef]) {
    for a in src {
        if let Some(existing) = dst.iter_mut().find(|x| x.name == a.name) {
            if a.writable {
                existing.writable = true;
            }
            if existing.reflect.is_none() && a.reflect.is_some() {
                existing.reflect = a.reflect.clone();
            }
        } else {
            dst.push(a.clone());
        }
    }
}

pub fn validate(parsed: ParsedIdl) -> ValidatedWebIdl {
    let mut interfaces = Vec::new();
    let mut iface_map: BTreeMap<String, usize> = BTreeMap::new();
    for iface in parsed.interfaces {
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
    for mixin in parsed.mixins {
        if mixin_map.contains_key(&mixin.name) {
            panic!(
                "{}:{}:{}: duplicate interface mixin '{}'",
                mixin.loc.file, mixin.loc.line, mixin.loc.col, mixin.name
            );
        }
        mixin_map.insert(mixin.name.clone(), mixin);
    }

    for (name, body, loc) in parsed.partial_interfaces {
        let Some(&idx) = iface_map.get(&name) else {
            panic!("{}:{}:{}: partial interface '{name}' has no base", loc.file, loc.line, loc.col);
        };
        interfaces[idx].members.extend_from(body);
    }

    for (name, body, loc) in parsed.partial_mixins {
        let Some(m) = mixin_map.get_mut(&name) else {
            panic!("{}:{}:{}: partial mixin '{name}' has no base", loc.file, loc.line, loc.col);
        };
        m.members.extend_from(body);
    }

    for inc in &parsed.includes {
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

    let mut reflect_entries = Vec::new();
    for iface in &mut interfaces {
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

    ValidatedWebIdl { interfaces, iface_map, mixin_map, reflect_entries }
}
