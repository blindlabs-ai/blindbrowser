//! Arena DOM, Shadow DOM, HTML5 parser, selector matcher, sanitizer, and forms.

pub mod dom_arena;
pub mod dom_shadow;
pub mod html5_entities;
pub mod html5_forms;
mod html5_tok_decl;
pub mod html5_tokenizer;
pub mod html5_tree;
mod html5_tree_modes;
mod html5_tree_state;
mod html5_tree_table;
pub mod html_dom;
pub(crate) mod html_parse;
pub(crate) mod html_query;
pub(crate) mod html_sanitize;
