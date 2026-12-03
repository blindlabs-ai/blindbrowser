//! Compiled WHATWG/W3C WebIDL inheritance DAG, constants, accessors, and reflection tables.
//! Generated at build time from `specs/webidl/*.idl` into `$OUT_DIR/webidl_gen.rs`.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReflectKind {
    String,
    Boolean,
    Long(i32),
    ULong(u32),
    Url,
}

include!(concat!(env!("OUT_DIR"), "/webidl_gen.rs"));

pub fn dag_parent(name: &str) -> Option<&'static str> {
    for &(iface, parent) in WEBIDL_DAG {
        if iface == name {
            return parent;
        }
    }
    None
}

pub fn dag_inherits(child: &str, ancestor: &str) -> bool {
    let mut cur = Some(child);
    for _ in 0..16 {
        let Some(name) = cur else {
            break;
        };
        if name == ancestor {
            return true;
        }
        cur = dag_parent(name);
    }
    false
}

pub fn dag_is_acyclic() -> bool {
    for &(iface, _) in WEBIDL_DAG {
        let mut cur = Some(iface);
        let mut terminated = false;
        for _ in 0..16 {
            let Some(name) = cur else {
                terminated = true;
                break;
            };
            let parent = dag_parent(name);
            if let Some(p) = parent {
                if !WEBIDL_DAG.iter().any(|&(k, _)| k == p) {
                    return false;
                }
            }
            cur = parent;
        }
        if !terminated {
            return false;
        }
    }
    true
}

pub fn lookup_constant(iface: &str, const_name: &str) -> Option<i64> {
    let mut cur = Some(iface);
    for _ in 0..16 {
        let Some(name) = cur else {
            break;
        };
        if let Some(&(_, list)) = WEBIDL_CONSTANTS.iter().find(|&&(k, _)| k == name) {
            if let Some(&(_, val)) = list.iter().find(|&&(c, _)| c == const_name) {
                return Some(val);
            }
        }
        cur = dag_parent(name);
    }
    None
}
