//! WHATWG ES module graph loader, `<script type="importmap">` resolver,
//! static import/export extractor, and `<script nomodule>` dispatch planner.

use crate::browser::agent_dom::resolve_script_url;
use crate::browser::canonical_url::CanonicalHttpUrl;
use crate::html_dom::{Document, NodeId, NodeKind, ScriptExecMode, ScriptTag};
use crate::html_sanitize::{is_zerojs_script_language, is_zerojs_script_type};
use std::collections::{HashMap, HashSet, VecDeque};

#[derive(Clone, Debug)]
enum JsonMini {
    Object(Vec<(String, JsonMini)>),
    Str(String),
    Null,
    Other,
}

struct JsonMiniParser<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> JsonMiniParser<'a> {
    fn new(src: &'a str) -> Self {
        Self { bytes: src.as_bytes(), pos: 0 }
    }

    fn skip_ws(&mut self) {
        while let Some(&b) = self.bytes.get(self.pos) {
            if matches!(b, b' ' | b'\t' | b'\r' | b'\n') {
                self.pos = self.pos.saturating_add(1);
            } else {
                break;
            }
        }
    }

    fn parse_str(&mut self) -> Option<String> {
        self.skip_ws();
        if self.bytes.get(self.pos) != Some(&b'"') {
            return None;
        }
        self.pos = self.pos.saturating_add(1);
        let mut out = String::new();
        while let Some(&b) = self.bytes.get(self.pos) {
            self.pos = self.pos.saturating_add(1);
            if b == b'"' {
                return Some(out);
            }
            if b == b'\\' {
                let &esc = self.bytes.get(self.pos)?;
                self.pos = self.pos.saturating_add(1);
                match esc {
                    b'"' => out.push('"'),
                    b'\\' => out.push('\\'),
                    b'/' => out.push('/'),
                    b'b' => out.push('\u{0008}'),
                    b'f' => out.push('\u{000C}'),
                    b'n' => out.push('\n'),
                    b'r' => out.push('\r'),
                    b't' => out.push('\t'),
                    b'u' => {
                        let hex_slice = self.bytes.get(self.pos..self.pos.saturating_add(4))?;
                        let hex_str = core::str::from_utf8(hex_slice).ok()?;
                        let code = u32::from_str_radix(hex_str, 16).ok()?;
                        self.pos = self.pos.saturating_add(4);
                        if let Some(ch) = char::from_u32(code) {
                            out.push(ch);
                        }
                    }
                    other => out.push(other as char),
                }
            } else {
                out.push(b as char);
            }
        }
        None
    }

    fn parse_val(&mut self, depth: usize) -> Option<JsonMini> {
        if depth > 32 {
            return None;
        }
        self.skip_ws();
        let &b = self.bytes.get(self.pos)?;
        match b {
            b'"' => self.parse_str().map(JsonMini::Str),
            b'{' => {
                self.pos = self.pos.saturating_add(1);
                let mut pairs = Vec::new();
                loop {
                    self.skip_ws();
                    if self.bytes.get(self.pos) == Some(&b'}') {
                        self.pos = self.pos.saturating_add(1);
                        return Some(JsonMini::Object(pairs));
                    }
                    let k = self.parse_str()?;
                    self.skip_ws();
                    if self.bytes.get(self.pos) != Some(&b':') {
                        return None;
                    }
                    self.pos = self.pos.saturating_add(1);
                    let v = self.parse_val(depth.saturating_add(1))?;
                    pairs.push((k, v));
                    self.skip_ws();
                    match self.bytes.get(self.pos) {
                        Some(b',') => self.pos = self.pos.saturating_add(1),
                        Some(b'}') => {
                            self.pos = self.pos.saturating_add(1);
                            return Some(JsonMini::Object(pairs));
                        }
                        _ => return None,
                    }
                }
            }
            b'[' => {
                self.pos = self.pos.saturating_add(1);
                loop {
                    self.skip_ws();
                    if self.bytes.get(self.pos) == Some(&b']') {
                        self.pos = self.pos.saturating_add(1);
                        return Some(JsonMini::Other);
                    }
                    let _ = self.parse_val(depth.saturating_add(1))?;
                    self.skip_ws();
                    match self.bytes.get(self.pos) {
                        Some(b',') => self.pos = self.pos.saturating_add(1),
                        Some(b']') => {
                            self.pos = self.pos.saturating_add(1);
                            return Some(JsonMini::Other);
                        }
                        _ => return None,
                    }
                }
            }
            b'n' if self.bytes.get(self.pos..self.pos.saturating_add(4)) == Some(b"null") => {
                self.pos = self.pos.saturating_add(4);
                Some(JsonMini::Null)
            }
            b't' if self.bytes.get(self.pos..self.pos.saturating_add(4)) == Some(b"true") => {
                self.pos = self.pos.saturating_add(4);
                Some(JsonMini::Other)
            }
            b'f' if self.bytes.get(self.pos..self.pos.saturating_add(5)) == Some(b"false") => {
                self.pos = self.pos.saturating_add(5);
                Some(JsonMini::Other)
            }
            b'-' | b'0'..=b'9' => {
                while let Some(&c) = self.bytes.get(self.pos) {
                    if matches!(c, b'-' | b'+' | b'.' | b'e' | b'E' | b'0'..=b'9') {
                        self.pos = self.pos.saturating_add(1);
                    } else {
                        break;
                    }
                }
                Some(JsonMini::Other)
            }
            _ => None,
        }
    }
}

pub(crate) fn is_url_like_specifier(spec: &str) -> bool {
    let t = spec.trim();
    t.starts_with('/')
        || t.starts_with("./")
        || t.starts_with("../")
        || t.starts_with("http://")
        || t.starts_with("https://")
        || t.starts_with("data:")
}

#[derive(Clone, Debug, Default)]
pub(crate) struct ImportMap {
    imports: Vec<(String, Option<String>)>,
    scopes: Vec<(String, Vec<(String, Option<String>)>)>,
}

fn resolve_import_map_url(base_url: &str, raw: &str) -> String {
    CanonicalHttpUrl::resolve(base_url, raw)
        .map(CanonicalHttpUrl::into_string)
        .unwrap_or_else(|_| resolve_script_url(base_url, raw))
}

fn normalize_specifier_map(
    pairs: Vec<(String, JsonMini)>,
    base_url: &str,
) -> Vec<(String, Option<String>)> {
    let mut out = Vec::new();
    for (raw_key, val) in pairs {
        if raw_key.is_empty() {
            continue;
        }
        let norm_key = if is_url_like_specifier(&raw_key) {
            resolve_import_map_url(base_url, &raw_key)
        } else {
            raw_key
        };
        let mapped = match val {
            JsonMini::Str(s) if !s.is_empty() => Some(resolve_import_map_url(base_url, &s)),
            _ => None,
        };
        if let Some(pos) = out.iter().position(|(k, _)| k == &norm_key) {
            out[pos].1 = mapped;
        } else {
            out.push((norm_key, mapped));
        }
    }
    crate::util_sort::sort_stable_by(&mut out, |a, b| b.0.len().cmp(&a.0.len()).then_with(|| a.0.cmp(&b.0)));
    out
}

fn match_specifier_map(
    norm_spec: &str,
    entries: &[(String, Option<String>)],
) -> Option<Option<String>> {
    for (key, target) in entries {
        if key == norm_spec {
            return Some(target.clone());
        }
        if key.ends_with('/') && norm_spec.starts_with(key.as_str()) {
            let suffix = norm_spec.get(key.len()..).unwrap_or("");
            let Some(addr) = target.as_deref() else {
                return Some(None);
            };
            if addr.ends_with('/') {
                let resolved = CanonicalHttpUrl::resolve(addr, suffix)
                    .ok()
                    .map(CanonicalHttpUrl::into_string);
                return Some(resolved);
            }
            return Some(None);
        }
    }
    None
}

impl ImportMap {
    pub(crate) fn import_aliases(&self) -> impl Iterator<Item = (&str, &str)> {
        self.imports
            .iter()
            .filter_map(|(k, v)| v.as_deref().map(|t| (k.as_str(), t)))
    }

    pub(crate) fn parse(json: &str, base_url: &str) -> Self {
        let mut map = Self::default();
        let mut parser = JsonMiniParser::new(json);
        let Some(JsonMini::Object(top)) = parser.parse_val(0) else {
            return map;
        };
        for (k, v) in top {
            match k.as_str() {
                "imports" => {
                    if let JsonMini::Object(entries) = v {
                        map.imports = normalize_specifier_map(entries, base_url);
                    }
                }
                "scopes" => {
                    if let JsonMini::Object(scopes) = v {
                        for (raw_scope, scope_val) in scopes {
                            if let JsonMini::Object(entries) = scope_val {
                                let scope_url = resolve_import_map_url(base_url, &raw_scope);
                                let norm = normalize_specifier_map(entries, base_url);
                                map.scopes.push((scope_url, norm));
                            }
                        }
                        crate::util_sort::sort_stable_by(&mut map.scopes, |a, b| b.0.len().cmp(&a.0.len()).then_with(|| a.0.cmp(&b.0)));
                    }
                }
                _ => {}
            }
        }
        map
    }

    pub(crate) fn merge(&mut self, other: ImportMap) {
        for (k, v) in other.imports {
            if let Some(pos) = self.imports.iter().position(|(ek, _)| ek == &k) {
                self.imports[pos].1 = v;
            } else {
                self.imports.push((k, v));
            }
        }
        crate::util_sort::sort_stable_by(&mut self.imports, |a, b| b.0.len().cmp(&a.0.len()).then_with(|| a.0.cmp(&b.0)));
        for (scope, entries) in other.scopes {
            if let Some(pos) = self.scopes.iter().position(|(es, _)| es == &scope) {
                for (k, v) in entries {
                    if let Some(ep) = self.scopes[pos].1.iter().position(|(ek, _)| ek == &k) {
                        self.scopes[pos].1[ep].1 = v;
                    } else {
                        self.scopes[pos].1.push((k, v));
                    }
                }
                crate::util_sort::sort_stable_by(&mut self.scopes[pos].1, |a, b| b.0.len().cmp(&a.0.len()).then_with(|| a.0.cmp(&b.0)));
            } else {
                self.scopes.push((scope, entries));
            }
        }
        crate::util_sort::sort_stable_by(&mut self.scopes, |a, b| b.0.len().cmp(&a.0.len()).then_with(|| a.0.cmp(&b.0)));
    }

    pub(crate) fn resolve(&self, specifier: &str, parent_url: &str) -> String {
        let trimmed = specifier.trim();
        let as_url = if is_url_like_specifier(trimmed) {
            Some(resolve_import_map_url(parent_url, trimmed))
        } else {
            None
        };
        let norm_spec = as_url.as_deref().unwrap_or(trimmed);

        for (scope_prefix, scope_entries) in &self.scopes {
            let scope_match = parent_url == scope_prefix
                || (scope_prefix.ends_with('/') && parent_url.starts_with(scope_prefix.as_str()));
            if scope_match {
                if let Some(found) = match_specifier_map(norm_spec, scope_entries) {
                    return found.unwrap_or_else(|| norm_spec.to_string());
                }
            }
        }
        if let Some(found) = match_specifier_map(norm_spec, &self.imports) {
            return found.unwrap_or_else(|| norm_spec.to_string());
        }
        norm_spec.to_string()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum ModTok {
    Ident(String),
    Str(String),
    Punct(char),
}

fn scan_quoted_js_str(bytes: &[u8], mut pos: usize, quote: u8) -> (String, usize) {
    let mut out = String::new();
    while let Some(&b) = bytes.get(pos) {
        pos = pos.saturating_add(1);
        if b == quote {
            break;
        }
        if b == b'\\' {
            if let Some(&esc) = bytes.get(pos) {
                pos = pos.saturating_add(1);
                out.push(esc as char);
            }
        } else {
            out.push(b as char);
        }
    }
    (out, pos)
}

fn skip_template_literal(bytes: &[u8], mut pos: usize) -> usize {
    let mut brace_depth = 0usize;
    while let Some(&b) = bytes.get(pos) {
        pos = pos.saturating_add(1);
        if b == b'\\' {
            pos = pos.saturating_add(1);
            continue;
        }
        if brace_depth == 0 {
            if b == b'`' {
                break;
            }
            if b == b'$' && bytes.get(pos) == Some(&b'{') {
                pos = pos.saturating_add(1);
                brace_depth = 1;
            }
        } else if b == b'{' {
            brace_depth = brace_depth.saturating_add(1);
        } else if b == b'}' {
            brace_depth = brace_depth.saturating_sub(1);
        } else if b == b'\'' || b == b'"' {
            let (_, nxt) = scan_quoted_js_str(bytes, pos, b);
            pos = nxt;
        } else if b == b'`' {
            pos = skip_template_literal(bytes, pos);
        }
    }
    pos
}

fn lex_module_tokens(source: &str) -> Vec<ModTok> {
    let bytes = source.as_bytes();
    let mut pos = 0usize;
    let mut toks = Vec::new();
    while let Some(&b) = bytes.get(pos) {
        if b.is_ascii_whitespace() {
            pos = pos.saturating_add(1);
            continue;
        }
        if b == b'/' && bytes.get(pos.saturating_add(1)) == Some(&b'/') {
            pos = pos.saturating_add(2);
            while let Some(&c) = bytes.get(pos) {
                pos = pos.saturating_add(1);
                if c == b'\n' {
                    break;
                }
            }
            continue;
        }
        if b == b'/' && bytes.get(pos.saturating_add(1)) == Some(&b'*') {
            pos = pos.saturating_add(2);
            while pos.saturating_add(1) < bytes.len() {
                if bytes[pos] == b'*' && bytes[pos.saturating_add(1)] == b'/' {
                    pos = pos.saturating_add(2);
                    break;
                }
                pos = pos.saturating_add(1);
            }
            continue;
        }
        if b == b'\'' || b == b'"' {
            let (s, nxt) = scan_quoted_js_str(bytes, pos.saturating_add(1), b);
            pos = nxt;
            toks.push(ModTok::Str(s));
            continue;
        }
        if b == b'`' {
            pos = skip_template_literal(bytes, pos.saturating_add(1));
            toks.push(ModTok::Punct('`'));
            continue;
        }
        if b.is_ascii_alphabetic() || b == b'_' || b == b'$' {
            let start = pos;
            pos = pos.saturating_add(1);
            while let Some(&c) = bytes.get(pos) {
                if c.is_ascii_alphanumeric() || c == b'_' || c == b'$' {
                    pos = pos.saturating_add(1);
                } else {
                    break;
                }
            }
            if let Some(ident) = source.get(start..pos) {
                toks.push(ModTok::Ident(ident.to_string()));
            }
            continue;
        }
        pos = pos.saturating_add(1);
        toks.push(ModTok::Punct(b as char));
    }
    toks
}

/// Extracts static `import` and `export ... from` module specifiers in stable
/// insertion order while ignoring comments, strings, templates, and dynamic `import(...)`.
pub(crate) fn extract_module_specifiers(source: &str) -> Vec<String> {
    let toks = lex_module_tokens(source);
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    let mut push_spec = |s: &str| {
        if !s.is_empty() && seen.insert(s.to_string()) {
            out.push(s.to_string());
        }
    };
    let mut i = 0usize;
    let mut brace_depth = 0usize;
    while let Some(tok) = toks.get(i) {
        if *tok == ModTok::Punct('{') {
            brace_depth = brace_depth.saturating_add(1);
            i = i.saturating_add(1);
            continue;
        }
        if *tok == ModTok::Punct('}') {
            brace_depth = brace_depth.saturating_sub(1);
            i = i.saturating_add(1);
            continue;
        }
        let prev_is_dot = i > 0 && toks.get(i.saturating_sub(1)) == Some(&ModTok::Punct('.'));
        if brace_depth == 0 && !prev_is_dot {
            if let ModTok::Ident(kw) = tok {
                if kw == "import" {
                    let nxt = toks.get(i.saturating_add(1));
                    if matches!(nxt, Some(ModTok::Punct('(') | ModTok::Punct('.'))) {
                        i = i.saturating_add(1);
                        continue;
                    }
                    if let Some(ModTok::Str(spec)) = nxt {
                        push_spec(spec);
                        i = i.saturating_add(2);
                        continue;
                    }
                    let mut j = i.saturating_add(1);
                    let mut inner_braces = 0usize;
                    while let Some(t) = toks.get(j) {
                        match t {
                            ModTok::Punct('{') => inner_braces = inner_braces.saturating_add(1),
                            ModTok::Punct('}') => inner_braces = inner_braces.saturating_sub(1),
                            ModTok::Punct(';') if inner_braces == 0 => break,
                            ModTok::Ident(w) if w == "from" && inner_braces == 0 => {
                                if let Some(ModTok::Str(spec)) = toks.get(j.saturating_add(1)) {
                                    push_spec(spec);
                                    j = j.saturating_add(1);
                                }
                                break;
                            }
                            _ => {}
                        }
                        j = j.saturating_add(1);
                    }
                    i = j.saturating_add(1);
                    continue;
                }
                if kw == "export" {
                    let mut j = i.saturating_add(1);
                    let mut inner_braces = 0usize;
                    let mut saw_star_or_brace = false;
                    while let Some(t) = toks.get(j) {
                        match t {
                            ModTok::Punct('*') if inner_braces == 0 => saw_star_or_brace = true,
                            ModTok::Punct('{') => {
                                if inner_braces == 0 && j == i.saturating_add(1) {
                                    saw_star_or_brace = true;
                                }
                                inner_braces = inner_braces.saturating_add(1);
                            }
                            ModTok::Punct('}') => inner_braces = inner_braces.saturating_sub(1),
                            ModTok::Punct(';') if inner_braces == 0 => break,
                            ModTok::Ident(w) if w == "from" && inner_braces == 0 && saw_star_or_brace => {
                                if let Some(ModTok::Str(spec)) = toks.get(j.saturating_add(1)) {
                                    push_spec(spec);
                                    j = j.saturating_add(1);
                                }
                                break;
                            }
                            ModTok::Ident(w)
                                if inner_braces == 0
                                    && matches!(w.as_str(), "default" | "const" | "let" | "var" | "function" | "class" | "async") =>
                            {
                                break;
                            }
                            _ => {}
                        }
                        j = j.saturating_add(1);
                    }
                    i = j.saturating_add(1);
                    continue;
                }
            }
        }
        i = i.saturating_add(1);
    }
    out
}

fn is_classic_js_script_attrs(doc: &Document, nid: NodeId) -> bool {
    if let Some(ty) = doc.get_attr(nid, "type").map(str::trim).filter(|s| !s.is_empty()) {
        return is_zerojs_script_type(ty);
    }
    if let Some(lang) = doc.get_attr(nid, "language").map(str::trim).filter(|s| !s.is_empty()) {
        return is_zerojs_script_language(lang);
    }
    true
}

#[derive(Clone, Debug)]
pub(crate) struct ScriptDispatchStep {
    pub(crate) script_index: usize,
    pub(crate) node_id: Option<NodeId>,
    pub(crate) is_module: bool,
    pub(crate) tag: ScriptTag,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct HtmlScriptPlan {
    pub(crate) import_map: ImportMap,
    pub(crate) modulepreload_urls: Vec<String>,
    pub(crate) steps: Vec<ScriptDispatchStep>,
}

fn is_script_modulepreload_destination(as_attr: Option<&str>) -> bool {
    let Some(raw) = as_attr.map(str::trim).filter(|s| !s.is_empty()) else {
        return true;
    };
    raw.eq_ignore_ascii_case("script")
        || raw.eq_ignore_ascii_case("worker")
        || raw.eq_ignore_ascii_case("sharedworker")
        || raw.eq_ignore_ascii_case("serviceworker")
        || raw.eq_ignore_ascii_case("audioworklet")
        || raw.eq_ignore_ascii_case("paintworklet")
}

fn is_stylesheet_path(url_or_href: &str) -> bool {
    let path = url_or_href.split(['?', '#']).next().unwrap_or(url_or_href).trim();
    let bytes = path.as_bytes();
    bytes.len() >= 4 && bytes[bytes.len() - 4..].eq_ignore_ascii_case(b".css")
}

pub(crate) fn build_html_script_plan(doc: &Document, base_url: &str) -> HtmlScriptPlan {
    let mut plan = HtmlScriptPlan::default();
    let mut ext_nodes: Vec<(NodeId, String, bool, bool)> = Vec::new();
    let mut inline_nodes: Vec<(NodeId, bool, bool, ScriptExecMode)> = Vec::new();

    for node in &doc.nodes {
        let NodeKind::Element(el) = &node.kind else { continue };
        if doc.is_in_inert_template(node.id) {
            continue;
        }
        if el.tag == "link" {
            let is_preload = doc
                .get_attr(node.id, "rel")
                .is_some_and(|r| r.split_ascii_whitespace().any(|t| t.eq_ignore_ascii_case("modulepreload")));
            if is_preload && is_script_modulepreload_destination(doc.get_attr(node.id, "as")) {
                if let Some(href) = doc.get_attr(node.id, "href").map(str::trim).filter(|s| !s.is_empty()) {
                    if !is_stylesheet_path(href) {
                        if let Ok(canon) = CanonicalHttpUrl::resolve(base_url, href) {
                            let url_str = canon.into_string();
                            if !is_stylesheet_path(&url_str) {
                                plan.modulepreload_urls.push(url_str);
                            }
                        }
                    }
                }
            }
            continue;
        }
        if el.tag != "script" {
            continue;
        }
        let ty = doc.get_attr(node.id, "type").map(|s| s.trim().to_ascii_lowercase());
        if ty.as_deref() == Some("importmap") {
            let json = doc.text_content(node.id);
            plan.import_map.merge(ImportMap::parse(&json, base_url));
            continue;
        }
        let is_module = ty.as_deref() == Some("module");
        if !is_module && !is_classic_js_script_attrs(doc, node.id) {
            continue;
        }
        let has_nomodule = doc.has_attr(node.id, "nomodule");
        if doc.has_attr(node.id, "src") {
            if let Some(src) = doc.get_attr(node.id, "src").map(str::trim).filter(|s| !s.is_empty()) {
                ext_nodes.push((node.id, src.to_string(), is_module, has_nomodule));
            }
        } else {
            let mode = if is_module {
                if doc.has_attr(node.id, "async") { ScriptExecMode::Async } else { ScriptExecMode::Defer }
            } else {
                ScriptExecMode::Classic
            };
            inline_nodes.push((node.id, is_module, has_nomodule, mode));
        }
    }

    let mut ext_cursor = 0usize;
    let mut inl_cursor = 0usize;
    let mut phase_a = Vec::new();
    let mut phase_async = Vec::new();
    let mut phase_b = Vec::new();
    for (script_index, tag) in doc.script_tags.iter().enumerate() {
        let tag_mode =
            doc.script_exec_modes.get(script_index).copied().unwrap_or(ScriptExecMode::Classic);
        let (node_id, is_module, has_nomodule) = match tag {
            ScriptTag::External(src) => {
                let mut found = (None, false, false);
                while let Some((nid, nsrc, is_mod, nomod)) = ext_nodes.get(ext_cursor) {
                    ext_cursor = ext_cursor.saturating_add(1);
                    if nsrc == src {
                        found = (Some(*nid), *is_mod, *nomod);
                        break;
                    }
                }
                found
            }
            ScriptTag::Inline(_) => {
                let mut found = (None, false, false);
                while let Some((nid, is_mod, nomod, nmode)) = inline_nodes.get(inl_cursor) {
                    inl_cursor = inl_cursor.saturating_add(1);
                    if *nmode == tag_mode {
                        found = (Some(*nid), *is_mod, *nomod);
                        break;
                    }
                }
                found
            }
        };
        if !is_module && has_nomodule {
            continue;
        }
        let step = ScriptDispatchStep {
            script_index,
            node_id,
            is_module,
            tag: tag.clone(),
        };
        // WHATWG HTML5 Sec 4.12.1.1: parser-inserted classic scripts run in document order
        // before `<script async>`, `<script defer>`, `<script type="module">`, and DOMContentLoaded.
        if !is_module && tag_mode == ScriptExecMode::Async {
            phase_async.push(step);
        } else if is_module || tag_mode == ScriptExecMode::Defer {
            phase_b.push(step);
        } else {
            phase_a.push(step);
        }
    }
    plan.steps.extend(phase_a);
    plan.steps.extend(phase_async);
    plan.steps.extend(phase_b);
    plan
}

#[derive(Clone, Debug)]
pub(crate) struct RootModuleEntry {
    pub(crate) script_index: usize,
    pub(crate) specifier_key: String,
    pub(crate) base_url: String,
    pub(crate) is_inline: bool,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct ModuleGraphState {
    pub(crate) import_map: ImportMap,
    pub(crate) sources: HashMap<String, String>,
    pub(crate) cached_specifiers: HashMap<String, String>,
    pub(crate) requested_modules: HashSet<String>,
    pub(crate) pending_queue: VecDeque<String>,
    pub(crate) delivered_modules: HashSet<String>,
    pub(crate) evaluated_modules: HashSet<String>,
    pub(crate) failed_modules: HashSet<String>,
    pub(crate) speculative_preloads: HashSet<String>,
    pub(crate) root_entries: Vec<RootModuleEntry>,
    pub(crate) deferred_inline_chunks: Vec<(u64, String, usize)>,
    pub(crate) deferred_ext_chunks: Vec<(u64, String, usize)>,
    pub(crate) revision: u64,
    pub(crate) synced_revision: u64,
    pub(crate) synced_ns_len: usize,
}

impl ModuleGraphState {
    pub(crate) fn revision(&self) -> u64 {
        self.revision
    }

    pub(crate) fn bump_revision(&mut self) {
        self.revision = self.revision.wrapping_add(1);
    }

    pub(crate) fn cached_specifiers(&self, key: &str) -> impl Iterator<Item = &str> {
        self.cached_specifiers
            .get(key)
            .map(String::as_str)
            .unwrap_or("")
            .split('\0')
            .filter(|s| !s.is_empty())
    }

    pub(crate) fn mark_evaluated(&mut self, key: String) -> bool {
        let inserted = self.evaluated_modules.insert(key);
        if inserted {
            self.bump_revision();
        }
        inserted
    }

    pub(crate) fn mark_failed(&mut self, key: String) -> bool {
        let inserted = self.failed_modules.insert(key);
        if inserted {
            self.bump_revision();
        }
        inserted
    }

    pub(crate) fn remove_pending_and_speculative(&mut self, url: &str) {
        let before = self.pending_queue.len();
        self.pending_queue.retain(|p| p != url);
        let removed_spec = self.speculative_preloads.remove(url);
        if self.pending_queue.len() != before || removed_spec {
            self.bump_revision();
        }
    }

    pub(crate) fn drop_speculative(&mut self, url: &str) {
        let before = self.pending_queue.len();
        self.pending_queue.retain(|p| p != url);
        let rm_req = self.requested_modules.remove(url);
        let rm_spec = self.speculative_preloads.remove(url);
        if self.pending_queue.len() != before || rm_req || rm_spec {
            self.bump_revision();
        }
    }

    pub(crate) fn clear(&mut self) {
        self.import_map = ImportMap::default();
        self.sources.clear();
        self.cached_specifiers.clear();
        self.requested_modules.clear();
        self.pending_queue.clear();
        self.delivered_modules.clear();
        self.evaluated_modules.clear();
        self.failed_modules.clear();
        self.speculative_preloads.clear();
        self.root_entries.clear();
        self.deferred_inline_chunks.clear();
        self.deferred_ext_chunks.clear();
        self.bump_revision();
        self.synced_revision = self.revision.wrapping_sub(1);
        self.synced_ns_len = 0;
    }

    pub(crate) fn enqueue_url(&mut self, url: String) -> bool {
        if url.is_empty() {
            return false;
        }
        let rm_spec = self.speculative_preloads.remove(&url);
        if self.delivered_modules.contains(&url)
            || self.failed_modules.contains(&url)
            || !self.requested_modules.insert(url.clone())
        {
            if rm_spec {
                self.bump_revision();
            }
            return false;
        }
        self.pending_queue.push_back(url);
        self.bump_revision();
        true
    }

    pub(crate) fn enqueue_preload_url(&mut self, url: String) -> bool {
        if self.enqueue_url(url.clone()) {
            self.speculative_preloads.insert(url);
            self.bump_revision();
            return true;
        }
        false
    }

    pub(crate) fn resolve_specifier(&self, raw_spec: &str, parent_url: &str) -> String {
        let out = self.import_map.resolve(raw_spec, parent_url);
        if is_url_like_specifier(&out) || out.starts_with("//") {
            if let Ok(canon) = CanonicalHttpUrl::resolve(parent_url, &out) {
                return canon.into_string();
            }
        }
        out
    }

    pub(crate) fn register_source(&mut self, key: String, base_url: &str, source: String) -> Vec<String> {
        self.pending_queue.retain(|u| u != &key);
        self.speculative_preloads.remove(&key);
        self.delivered_modules.insert(key.clone());
        let specs = extract_module_specifiers(&source);
        let joined = specs.join("\0");
        let mut newly_enqueued = Vec::new();
        for raw_spec in specs {
            let dep_url = self.resolve_specifier(&raw_spec, base_url);
            if dep_url != key && is_url_like_specifier(&dep_url) && self.enqueue_url(dep_url.clone()) {
                newly_enqueued.push(dep_url);
            }
        }
        self.cached_specifiers.insert(key.clone(), joined);
        self.sources.insert(key, source);
        self.bump_revision();
        newly_enqueued
    }

    pub(crate) fn pending_urls(&self) -> Vec<String> {
        self.pending_queue.iter().cloned().collect()
    }
}
