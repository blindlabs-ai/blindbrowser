//! JS/TS lexer, parser, TypeScript stripper, and register bytecode compiler.

pub(crate) mod reg_ast;
pub(crate) mod reg_compile_ctx;
pub(crate) mod reg_compile_ctrl;
pub(crate) mod reg_compile_expr;
pub(crate) mod reg_compile_ops;
pub mod reg_compiler;
pub(crate) mod reg_lazy;
pub(crate) mod reg_lex;
pub mod reg_opt;
pub(crate) mod reg_opt_cfg;
pub(crate) mod reg_parse_expr;
pub(crate) mod reg_parse_prim;
pub(crate) mod reg_parse_stmt;
pub mod ts_strip;
pub(crate) mod ts_strip_scan;
