//! Register VM function/method/constructor invocation and deterministic microtask draining.

mod class_super;
mod ctors_prom;
mod dispatch;
mod method_call;
mod new_microtasks;
mod parse_date_uri;
mod proto_tearoff;
mod proto_tearoff_ext;
mod reflect_date;
mod set_es2025;
mod types;

pub(crate) use parse_date_uri::is_obj_override;
pub(crate) use types::ClassStaticLookup;
