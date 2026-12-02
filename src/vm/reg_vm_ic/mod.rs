//! Heap allocation, Hidden-Class Inline Cache property access, and closure capture.

mod alloc_prom;
mod class_proto;
mod prop_read;
mod prop_write;
mod proto_resolve;
mod regex_compile;
mod regex_exec;
mod slots_upvals;
mod types;

pub(crate) use regex_exec::{regex_find, regex_find_detailed};
pub(crate) use types::{ProxyTrapLookup, ReDetailedMatch};
