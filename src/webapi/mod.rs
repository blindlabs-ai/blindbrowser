//! WHATWG/W3C Web Platform APIs, WebIDL inheritance table, and per-origin storage.

pub(crate) mod reg_cookies;
pub mod reg_storage;
pub mod reg_webapi;
pub(crate) mod webapi_abort_ws;
pub(crate) mod webapi_crypto_text;
pub(crate) mod webapi_cssom;
pub(crate) mod webapi_custom_elements;
pub(crate) mod webapi_dataview;
pub(crate) mod webapi_dispatch;
pub(crate) mod webapi_doc;
pub(crate) mod webapi_dom_nodes;
pub(crate) mod webapi_dom_parser;
pub(crate) mod webapi_dom_proto;
pub(crate) mod webapi_elem;
pub(crate) mod webapi_events;
pub(crate) mod webapi_fetch;
pub(crate) mod webapi_file_css;
pub(crate) mod webapi_geom;
pub(crate) mod webapi_headers_usp;
pub(crate) mod webapi_intl_extra;
pub(crate) mod webapi_media;
pub(crate) mod webapi_observers;
pub use webapi_observers::deliver_intersection_observers;
pub(crate) mod webapi_platform;
pub(crate) mod webapi_readable_stream;
pub(crate) mod webapi_registry;
pub(crate) mod webapi_registry_kinds;
pub(crate) mod webapi_streams_intl;
pub(crate) mod webapi_timers;
pub(crate) mod webapi_tree_walker;
pub(crate) mod webapi_typed_arrays;
pub mod webapi_url;
pub(crate) mod webapi_weak;
pub(crate) mod webapi_window;
pub(crate) mod webapi_xhr;
pub(crate) mod webapi_xpath;
pub(crate) mod webapi_xpath_parse;
pub mod webidl_coerce;
pub mod webidl_reflect;
pub mod webidl_table;

#[cfg(test)]
mod reg_storage_tests;
#[cfg(test)]
mod reg_webapi_tests_a;
#[cfg(test)]
mod reg_webapi_tests_b;
