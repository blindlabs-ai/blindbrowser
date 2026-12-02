//! Arena DOM, Shadow DOM, HTML5 parser, selector matcher, sanitizer, and forms.

pub mod dom_arena;
pub mod dom_shadow;
pub mod html5_entities;
pub mod html5_forms;
pub mod html5_tree;
pub mod html_dom;
pub(crate) mod html_parse;
pub(crate) mod html_query;
pub(crate) mod html_sanitize;
