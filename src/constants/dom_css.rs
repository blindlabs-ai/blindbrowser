//! Shared HTML sanitization, script MIME, and CSS layout tag tables.

/// Tags stripped strictly by static HTML sanitization (`html_sanitize.rs`).
/// Dynamic JS `document.createElement("iframe")` uses explicit policy rules so
/// inert iframe DOM nodes remain constructible without script execution.
pub const STRIPPED_HTML_TAGS: &[&str] = &["iframe", "object", "embed", "applet", "base"];

pub const VOID_HTML_TAGS: &[&str] = &[
    "input", "br", "hr", "img", "meta", "link", "area", "col", "source", "wbr",
];

pub const NON_VISUAL_HTML_TAGS: &[&str] = &[
    "head", "title", "script", "style", "meta", "link", "noscript",
];

pub const DATA_JS_MIME_TYPES: &[&str] = &[
    "text/javascript",
    "application/javascript",
    "application/x-javascript",
    "text/ecmascript",
    "application/ecmascript",
    "text/zerojs",
];

pub const JS_SCRIPT_MIME_TYPES: &[&str] = &[
    "",
    "text/zerojs",
    "application/ecmascript",
    "application/javascript",
    "application/x-ecmascript",
    "application/x-javascript",
    "text/ecmascript",
    "text/javascript",
    "text/javascript1.0",
    "text/javascript1.1",
    "text/javascript1.2",
    "text/javascript1.3",
    "text/javascript1.4",
    "text/javascript1.5",
    "text/jscript",
    "text/livescript",
    "text/x-ecmascript",
    "text/x-javascript",
];

pub const BLOCK_SCOPE_CLOSE_TAGS: &[&str] = &[
    "address", "article", "aside", "blockquote", "details", "dialog", "dd", "div", "dl", "dt",
    "fieldset", "figcaption", "figure", "footer", "form", "h1", "h2", "h3", "h4", "h5", "h6",
    "header", "hr", "li", "main", "nav", "ol", "p", "pre", "section", "table", "ul",
];

pub const P_SCOPE_BARRIER_TAGS: &[&str] = &["table", "td", "th", "button", "li", "section"];

pub const TABLE_SCOPE_TAGS: &[&str] = &["td", "th", "tr", "thead", "tbody", "tfoot"];

pub const INLINE_HTML_TAGS: &[&str] = &[
    "span", "a", "strong", "em", "b", "i", "code", "small", "kbd", "abbr", "time", "label",
];
