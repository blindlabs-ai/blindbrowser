//! BlindBrowser V2 + ZeroRun V2 (ZeroJS/ZeroTS): zero-dependency minified secure browser
//! engine, HTML5/CSS/SVG/Canvas2D layout, 64-bit NaN-boxed register bytecode VM,
//! TypeScript stripper, and native agentic CoW DOM.

#![forbid(unsafe_code)]

pub mod browser;
pub mod compiler;
pub mod constants;
pub mod css;
pub mod dom;
pub mod legacy_vm;
pub mod render;
pub mod vm;
pub mod webapi;

pub use browser::{agent_dom, browser_chrome, browser_events, browser_storage};
pub(crate) use browser::{agent_types, sha256};

pub use compiler::{reg_compiler, ts_strip};
pub(crate) use compiler::{
    reg_ast, reg_compile_ctx, reg_compile_ctrl, reg_compile_expr, reg_compile_ops, reg_lex,
    reg_parse_expr, reg_parse_prim, reg_parse_stmt, ts_strip_scan,
};

pub use css::{
    css_cascade, css_flex_table, css_grid_table, css_layout, css_measure, css_selectors, css_text,
    css_values,
};
pub(crate) use css::{css_apply_v2, css_flex, css_parse, css_props};

pub use dom::{html5_entities, html5_forms, html5_tree, html_dom};
pub(crate) use dom::{html_parse, html_query, html_sanitize};

pub use legacy_vm::{zero_js_ast, zero_js_vm};
pub(crate) use legacy_vm::{
    zero_js_bytecode, zero_js_dom, zero_js_emit, zero_js_expr, zero_js_lex, zero_js_primary,
    zero_js_stmt,
};

pub use render::{svg_canvas, svg_parse, svg_raster};

pub use vm::{nanbox, reg_bytecode, reg_intrinsics, reg_vm};
pub(crate) use vm::{
    nanbox_shape, reg_intrinsics_std, reg_json, reg_mop, reg_vm_call, reg_vm_ic, reg_vm_ops,
};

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
