//! Standard intrinsics part 2: Map, Set, Uint8Array, Math, crypto.sha256,
//! Promise microtasks, console, Zero.parseHtml, DOM, and fetch/blindFetch.

mod collections_ht;
mod dom_events_fetch;
mod elem_methods;
mod host_ctors;
mod iterator_helpers;
mod math_prom;
mod std_methods;
mod structured_clone;
mod typed_array_methods;

pub(crate) use collections_ht::{coll_live_pairs, ht_delete, ht_lookup, ht_upsert};
pub(crate) use dom_events_fetch::{
    apply_char_data_method, build_dom_event_path, check_url_hygiene,
    doc_create_and_upgrade_element_opt, eval_reg_fetch, eval_reg_fetch_async, resolve_page_url,
    url_origin, KEY_EV_PATH,
};
pub(crate) use host_ctors::{
    call_host_fn_method, call_host_method, call_object_proto_method, is_object_proto_method,
    new_std_ctor,
};
pub(crate) use iterator_helpers::{
    call_iterator_proto_method, exec_iter_helper_next, group_by, iterator_from,
};
pub(crate) use std_methods::{
    call_std_obj_method, call_std_obj_method_native, resolve_promise_species_ctor,
};
