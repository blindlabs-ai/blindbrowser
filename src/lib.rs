//! BlindBrowser V2 + ZeroRun V2 (ZeroJS/ZeroTS): zero-dependency minified secure browser
//! engine, HTML5/CSS/SVG/Canvas2D layout, 64-bit NaN-boxed register bytecode VM,
//! TypeScript stripper, and native agentic CoW DOM.

#![forbid(unsafe_code)]

pub mod agent_dom;
mod agent_types;
pub mod browser_chrome;
pub mod browser_events;
pub mod browser_storage;
mod css_apply_v2;
pub mod css_cascade;
mod css_flex;
pub mod css_flex_table;
pub mod css_grid_table;
pub mod css_layout;
pub mod css_measure;
mod css_parse;
mod css_props;
pub mod css_selectors;
pub mod css_text;
pub mod css_values;
pub mod html5_entities;
pub mod html5_forms;
pub mod html5_tree;
pub mod html_dom;
mod html_parse;
mod html_query;
mod html_sanitize;
pub mod nanbox;
mod nanbox_shape;
mod reg_ast;
pub mod reg_bytecode;
mod reg_compile_ctx;
mod reg_compile_ctrl;
mod reg_compile_expr;
mod reg_compile_ops;
pub mod reg_compiler;
pub mod reg_intrinsics;
mod reg_intrinsics_std;
mod reg_intrinsics_val;
mod reg_json;
mod reg_lex;
mod reg_mop;
mod reg_parse_expr;
mod reg_parse_prim;
mod reg_parse_stmt;
pub mod reg_vm;
mod reg_vm_call;
mod reg_vm_ic;
mod reg_vm_ops;
mod sha256;
pub mod svg_canvas;
pub mod svg_parse;
pub mod svg_raster;
pub mod ts_strip;
mod ts_strip_scan;
pub mod zero_js_ast;
mod zero_js_bytecode;
mod zero_js_dom;
mod zero_js_elem;
mod zero_js_emit;
mod zero_js_expr;
mod zero_js_lex;
mod zero_js_primary;
mod zero_js_stmt;
pub mod zero_js_vm;
mod zero_js_vm_ops;

pub use agent_dom::{
    ActionReceipt, AgentAction, AgentNode, AgentRole, AgentSnapshot, BrowserError, BrowserTab,
    PageLoadReport,
};
pub use browser_chrome::BrowserWorkspace;
pub use css_cascade::MediaEnv;
pub use css_grid_table::layout_document_v2;
pub use css_layout::{compute_layout, ColorRgba, HitRegion, LayoutScene, PaintCmd, RectU32};
pub use html5_forms::{extract_forms, form_submit_url, FormField, FormModel};
pub use html5_tree::parse_html5;
pub use html_dom::{
    parse_html_sanitized, Attr, Document, DomNode, ElementData, NodeId, NodeKind, SanitizeStats,
    ScriptTag,
};
pub use nanbox::{JsWord, PropIc, ShapeId, ShapeTable, SymId, SymbolTable};
pub use reg_vm::{FetchHook, RegVm};
pub use svg_canvas::Canvas2dContext;
pub use ts_strip::strip_typescript;
pub use zero_js_ast::JsTrap;
pub use zero_js_dom::{JsPolicy, JsVal, NetCapability};
pub use zero_js_vm::ZeroJsVm;
