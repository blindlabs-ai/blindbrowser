//! WHATWG Section 13.2.6 HTML5 tree builder state, stack scope helpers, and adoption agency.

use crate::dom::html5_tokenizer::{Html5TokCursor, Html5TokState};
use crate::html5_entities::replace_nul_fffd;
use crate::html5_forms::sync_form_controls;
use crate::html_dom::{
    assign_slots, shadow_root_ancestor, Document, DomNodeRole, HtmlNamespace, NodeId, NodeKind,
    ScriptExecMode, ScriptTag, ShadowMode, MAX_DOM_DEPTH,
};
use crate::html_sanitize::{is_allowed_script_attrs, is_blocked_tag};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum InsertionMode {
    Initial,
    BeforeHtml,
    BeforeHead,
    InHead,
    InHeadNoscript,
    AfterHead,
    InBody,
    Text,
    InTable,
    InTableText,
    InCaption,
    InColumnGroup,
    InTableBody,
    InRow,
    InCell,
    InSelect,
    InSelectInTable,
    InTemplate,
    AfterBody,
    InFrameset,
    AfterFrameset,
    AfterAfterBody,
    AfterAfterFrameset,
}

#[derive(Clone, Debug)]
pub(crate) enum ActiveFmtEntry {
    Marker,
    Element {
        node_id: NodeId,
        tag: String,
        attrs: Vec<(String, String)>,
        ns: HtmlNamespace,
    },
}

#[derive(Clone, Copy)]
pub(crate) struct ParseOpts {
    pub(crate) collect_scripts: bool,
    pub(crate) scripting: bool,
    pub(crate) is_fragment: bool,
    pub(crate) strip_blocked_tags: bool,
    pub(crate) omit_exec_script_text: bool,
}

pub(crate) struct TreeBuilder {
    pub(crate) doc: Document,
    pub(crate) cursor: Html5TokCursor,
    pub(crate) opts: ParseOpts,
    pub(crate) allow_inert_script_nodes: bool,
    pub(crate) mode: InsertionMode,
    pub(crate) original_mode: InsertionMode,
    pub(crate) template_modes: Vec<InsertionMode>,
    pub(crate) open_elements: Vec<NodeId>,
    pub(crate) active_fmt: Vec<ActiveFmtEntry>,
    pub(crate) head_element: Option<NodeId>,
    pub(crate) form_element: Option<NodeId>,
    pub(crate) frameset_ok: bool,
    pub(crate) foster_parenting: bool,
    pub(crate) strip_leading_lf: bool,
    pub(crate) pending_table_chars: String,
    pub(crate) context_elem: Option<NodeId>,
    pub(crate) frag_root_html: Option<NodeId>,
    pub(crate) skip_blocked: Option<(String, usize)>,
}

const BASE_SCOPE_HTML: &[&str] = &[
    "applet", "caption", "html", "table", "td", "th", "marquee", "object", "template",
];
const LIST_SCOPE_HTML: &[&str] = &[
    "applet", "caption", "html", "table", "td", "th", "marquee", "object", "template", "ol", "ul",
];
const BUTTON_SCOPE_HTML: &[&str] = &[
    "applet", "caption", "html", "table", "td", "th", "marquee", "object", "template", "button",
];
const TABLE_SCOPE_HTML: &[&str] = &["html", "table", "template"];

pub(crate) fn is_html_ws_str(s: &str) -> bool {
    s.chars().all(|c| matches!(c, '\t' | '\n' | '\x0C' | ' '))
}

pub(crate) fn split_leading_html_ws(s: &str) -> (&str, &str) {
    let idx = s
        .char_indices()
        .find(|&(_, c)| !matches!(c, '\t' | '\n' | '\x0C' | ' '))
        .map_or(s.len(), |(i, _)| i);
    (&s[..idx], &s[idx..])
}

pub(crate) fn is_formatting_tag(tag: &str) -> bool {
    matches!(
        tag,
        "a" | "b"
            | "big"
            | "code"
            | "em"
            | "font"
            | "i"
            | "nobr"
            | "s"
            | "small"
            | "strike"
            | "strong"
            | "tt"
            | "u"
    )
}

pub(crate) fn is_special_tag(ns: HtmlNamespace, tag: &str) -> bool {
    match ns {
        HtmlNamespace::Html => matches!(
            tag,
            "address"
                | "applet"
                | "area"
                | "article"
                | "aside"
                | "base"
                | "basefont"
                | "bgsound"
                | "blockquote"
                | "body"
                | "br"
                | "button"
                | "caption"
                | "center"
                | "col"
                | "colgroup"
                | "dd"
                | "details"
                | "dir"
                | "div"
                | "dl"
                | "dt"
                | "embed"
                | "fieldset"
                | "figcaption"
                | "figure"
                | "footer"
                | "form"
                | "frame"
                | "frameset"
                | "h1"
                | "h2"
                | "h3"
                | "h4"
                | "h5"
                | "h6"
                | "head"
                | "header"
                | "hgroup"
                | "hr"
                | "html"
                | "iframe"
                | "img"
                | "input"
                | "keygen"
                | "li"
                | "link"
                | "listing"
                | "main"
                | "marquee"
                | "menu"
                | "meta"
                | "nav"
                | "noembed"
                | "noframes"
                | "noscript"
                | "object"
                | "ol"
                | "p"
                | "param"
                | "plaintext"
                | "pre"
                | "script"
                | "search"
                | "section"
                | "select"
                | "source"
                | "style"
                | "summary"
                | "table"
                | "tbody"
                | "td"
                | "template"
                | "textarea"
                | "tfoot"
                | "th"
                | "thead"
                | "title"
                | "tr"
                | "track"
                | "ul"
                | "wbr"
                | "xmp"
        ),
        HtmlNamespace::MathMl => {
            matches!(tag, "mi" | "mo" | "mn" | "ms" | "mtext" | "annotation-xml")
        }
        HtmlNamespace::Svg => matches!(tag, "foreignObject" | "desc" | "title"),
    }
}

fn is_scope_barrier_foreign(ns: HtmlNamespace, tag: &str) -> bool {
    match ns {
        HtmlNamespace::MathMl => {
            matches!(tag, "mi" | "mo" | "mn" | "ms" | "mtext" | "annotation-xml")
        }
        HtmlNamespace::Svg => matches!(tag, "foreignObject" | "desc" | "title"),
        HtmlNamespace::Html => false,
    }
}

fn is_implied_end_tag(tag: &str, thorough: bool) -> bool {
    let base = matches!(
        tag,
        "dd" | "dt" | "li" | "optgroup" | "option" | "p" | "rb" | "rp" | "rt" | "rtc"
    );
    base || (thorough
        && matches!(
            tag,
            "caption" | "colgroup" | "tbody" | "td" | "tfoot" | "th" | "thead" | "tr"
        ))
}

fn parse_context_spec(ctx: &str) -> (HtmlNamespace, String) {
    let trimmed = ctx.trim();
    if let Some(rest) = trimmed.strip_prefix("svg ") {
        (HtmlNamespace::Svg, rest.trim().to_string())
    } else if let Some(rest) = trimmed.strip_prefix("math ") {
        (HtmlNamespace::MathMl, rest.trim().to_string())
    } else {
        (HtmlNamespace::Html, trimmed.to_ascii_lowercase())
    }
}

impl TreeBuilder {
    /// Initializes a WHATWG Section 13.2.6 tree builder for full-document or fragment mode.
    pub(crate) fn new(html: &str, context: Option<&str>, opts: ParseOpts) -> Self {
        let mut doc = Document::empty();
        let mut open_elements = Vec::new();
        let mut template_modes = Vec::new();
        let mut context_elem = None;
        let mut frag_root_html = None;
        let mut init_state = Html5TokState::Data;
        let mut last_start: Option<String> = None;

        if opts.is_fragment {
            let (ns, tag) = context
                .map(parse_context_spec)
                .filter(|(_, t)| !t.is_empty())
                .unwrap_or((HtmlNamespace::Html, "body".to_string()));
            if ns == HtmlNamespace::Html {
                init_state = match tag.as_str() {
                    "title" | "textarea" => Html5TokState::Rcdata,
                    "style" | "xmp" | "iframe" | "noembed" | "noframes" => Html5TokState::Rawtext,
                    "script" => Html5TokState::ScriptData,
                    "noscript" if opts.scripting => Html5TokState::Rawtext,
                    "plaintext" => Html5TokState::Plaintext,
                    _ => Html5TokState::Data,
                };
                if matches!(
                    tag.as_str(),
                    "title" | "textarea" | "style" | "xmp" | "iframe" | "noembed" | "noframes"
                        | "script" | "noscript" | "plaintext"
                ) {
                    last_start = Some(tag.clone());
                }
            }
            let ctx_id = doc.create_element_ns(&tag, ns, ns != HtmlNamespace::Html);
            let root_html = doc.create_element("html");
            open_elements.push(root_html);
            if ns == HtmlNamespace::Html && tag == "template" {
                template_modes.push(InsertionMode::InTemplate);
            }
            context_elem = Some(ctx_id);
            frag_root_html = Some(root_html);
        }

        let cursor = Html5TokCursor::new(html, init_state, last_start.as_deref(), false);
        let mut tb = Self {
            doc,
            cursor,
            opts,
            allow_inert_script_nodes: false,
            mode: InsertionMode::Initial,
            original_mode: InsertionMode::Initial,
            template_modes,
            open_elements,
            active_fmt: Vec::new(),
            head_element: None,
            form_element: None,
            frameset_ok: true,
            foster_parenting: false,
            strip_leading_lf: false,
            pending_table_chars: String::new(),
            context_elem,
            frag_root_html,
            skip_blocked: None,
        };
        if opts.is_fragment {
            tb.reset_insertion_mode();
        }
        tb
    }

    pub(crate) fn current_node(&self) -> Option<NodeId> {
        self.open_elements.last().copied()
    }

    pub(crate) fn adjusted_current_node(&self) -> Option<NodeId> {
        if self.opts.is_fragment && self.open_elements.len() == 1 {
            self.context_elem.or_else(|| self.current_node())
        } else {
            self.current_node()
        }
    }

    pub(crate) fn tag_of(&self, nid: NodeId) -> &str {
        self.doc.element(nid).map_or("", |e| e.tag.as_str())
    }

    pub(crate) fn ns_of(&self, nid: NodeId) -> HtmlNamespace {
        self.doc
            .element(nid)
            .map_or(HtmlNamespace::Html, |e| e.namespace)
    }

    pub(crate) fn is_html_tag(&self, nid: NodeId, tag: &str) -> bool {
        self.doc
            .element(nid)
            .is_some_and(|e| e.namespace == HtmlNamespace::Html && e.tag == tag)
    }

    pub(crate) fn in_template_on_stack(&self) -> bool {
        self.open_elements
            .iter()
            .any(|&nid| self.is_html_tag(nid, "template") || self.doc.is_shadow_root(nid))
    }

    pub(crate) fn is_blocked_for_mode(&self, tag: &str) -> bool {
        if !self.opts.strip_blocked_tags {
            return false;
        }
        let allow_base = tag == "base" && self.opts.collect_scripts;
        let allow_script = self.opts.collect_scripts || self.allow_inert_script_nodes;
        (is_blocked_tag(tag) && !allow_base) || (tag == "script" && !allow_script)
    }

    fn in_scope_with(&self, targets: &[&str], barriers: &[&str], check_foreign: bool) -> bool {
        for &nid in self.open_elements.iter().rev() {
            if self.doc.is_shadow_root(nid) {
                return false;
            }
            let Some(el) = self.doc.element(nid) else {
                continue;
            };
            if el.namespace == HtmlNamespace::Html && targets.iter().any(|&t| el.tag == t) {
                return true;
            }
            if el.namespace == HtmlNamespace::Html && barriers.iter().any(|&b| el.tag == b) {
                return false;
            }
            if check_foreign && is_scope_barrier_foreign(el.namespace, &el.tag) {
                return false;
            }
        }
        false
    }

    pub(crate) fn in_scope(&self, tag: &str) -> bool {
        self.in_scope_with(&[tag], BASE_SCOPE_HTML, true)
    }

    pub(crate) fn in_scope_any(&self, tags: &[&str]) -> bool {
        self.in_scope_with(tags, BASE_SCOPE_HTML, true)
    }

    pub(crate) fn in_list_item_scope(&self, tag: &str) -> bool {
        self.in_scope_with(&[tag], LIST_SCOPE_HTML, true)
    }

    pub(crate) fn in_button_scope(&self, tag: &str) -> bool {
        self.in_scope_with(&[tag], BUTTON_SCOPE_HTML, true)
    }

    pub(crate) fn in_table_scope(&self, tag: &str) -> bool {
        self.in_scope_with(&[tag], TABLE_SCOPE_HTML, false)
    }

    pub(crate) fn in_select_scope(&self, tag: &str) -> bool {
        for &nid in self.open_elements.iter().rev() {
            if self.doc.is_shadow_root(nid) {
                return false;
            }
            let Some(el) = self.doc.element(nid) else {
                continue;
            };
            if el.namespace == HtmlNamespace::Html && el.tag == tag {
                return true;
            }
            if el.namespace != HtmlNamespace::Html || (el.tag != "optgroup" && el.tag != "option") {
                return false;
            }
        }
        false
    }

    fn resolve_container(&self, target: NodeId) -> NodeId {
        if self.is_html_tag(target, "template") {
            self.doc.template_content(target).unwrap_or(target)
        } else {
            target
        }
    }

    fn is_table_foster_host_id(&self, nid: NodeId) -> bool {
        self.doc.element(nid).is_some_and(|e| {
            e.namespace == HtmlNamespace::Html
                && matches!(
                    e.tag.as_str(),
                    "table" | "tbody" | "tfoot" | "thead" | "tr"
                )
        })
    }

    pub(crate) fn appropriate_insert_place(
        &self,
        override_target: Option<NodeId>,
    ) -> (NodeId, Option<NodeId>) {
        let target = override_target.unwrap_or_else(|| self.current_node().unwrap_or(self.doc.root));
        if self.foster_parenting && self.is_table_foster_host_id(target) {
            let last_tpl = self
                .open_elements
                .iter()
                .rposition(|&nid| self.is_html_tag(nid, "template"));
            let last_tbl = self
                .open_elements
                .iter()
                .rposition(|&nid| self.is_html_tag(nid, "table"));
            if let Some(tpl_pos) = last_tpl {
                if last_tbl.is_none_or(|tbl_pos| tpl_pos > tbl_pos) {
                    return (self.resolve_container(self.open_elements[tpl_pos]), None);
                }
            }
            if let Some(tbl_pos) = last_tbl {
                let tbl_id = self.open_elements[tbl_pos];
                if let Some(parent) = self.doc.node(tbl_id).and_then(|n| n.parent) {
                    return (parent, Some(tbl_id));
                }
                if tbl_pos > 0 {
                    return (self.resolve_container(self.open_elements[tbl_pos - 1]), None);
                }
            }
            if let Some(&first) = self.open_elements.first() {
                return (self.resolve_container(first), None);
            }
        }
        (self.resolve_container(target), None)
    }

    pub(crate) fn insert_node_at(
        &mut self,
        nid: NodeId,
        parent: NodeId,
        before: Option<NodeId>,
    ) {
        if before.is_some() {
            let _ = self.doc.insert_before(parent, nid, before);
        } else {
            let _ = self.doc.append_child(parent, nid);
        }
    }

    pub(crate) fn insert_chars(&mut self, raw: &str) {
        if raw.is_empty() {
            return;
        }
        let clean = replace_nul_fffd(raw);
        let (parent, before) = self.appropriate_insert_place(None);
        let prev_text_id = self.doc.node(parent).and_then(|pnode| {
            let idx = match before {
                Some(ref_id) => pnode.children.iter().position(|&c| c == ref_id)?,
                None => pnode.children.len(),
            };
            idx.checked_sub(1).and_then(|i| pnode.children.get(i).copied())
        });
        if let Some(tid) = prev_text_id {
            if let Some(NodeKind::Text(ref mut prev)) = self.doc.nodes.get_mut(tid).map(|n| &mut n.kind) {
                prev.push_str(&clean);
                return;
            }
        }
        let tid = self.doc.create_text(&clean);
        self.insert_node_at(tid, parent, before);
    }

    pub(crate) fn insert_comment(&mut self, data: &str, to_root: bool) {
        let cid = self.doc.create_comment(data);
        if to_root {
            let _ = self.doc.append_child(self.doc.root, cid);
        } else {
            let (parent, before) = self.appropriate_insert_place(None);
            self.insert_node_at(cid, parent, before);
        }
    }

    pub(crate) fn create_and_insert_elem(
        &mut self,
        tag: &str,
        ns: HtmlNamespace,
        attrs: &[(String, String)],
        push_stack: bool,
    ) -> NodeId {
        let eid = self.doc.create_element_ns(tag, ns, ns != HtmlNamespace::Html);
        for (k, v) in attrs {
            let _ = self.doc.set_attr(eid, k, v);
            let adjusted = if ns == HtmlNamespace::Svg {
                crate::html5_tree::adjust_svg_attr_name(k)
            } else if ns == HtmlNamespace::MathMl && k.eq_ignore_ascii_case("definitionurl") {
                Some("definitionURL")
            } else {
                None
            };
            if let Some(camel) = adjusted {
                if let Some(el) = self.doc.element_mut(eid) {
                    if let Some(a) = el.attrs.iter_mut().find(|a| a.name.eq_ignore_ascii_case(k)) {
                        a.name = camel.to_string();
                    }
                }
            }
        }
        let (parent, before) = self.appropriate_insert_place(None);
        if self.open_elements.len() < MAX_DOM_DEPTH {
            self.insert_node_at(eid, parent, before);
            if push_stack {
                self.open_elements.push(eid);
            }
        }
        eid
    }

    pub(crate) fn insert_html_elem(
        &mut self,
        tag: &str,
        attrs: &[(String, String)],
        push_stack: bool,
    ) -> NodeId {
        self.create_and_insert_elem(tag, HtmlNamespace::Html, attrs, push_stack)
    }

    pub(crate) fn try_open_template(&mut self, attrs: &[(String, String)], is_head: bool) {
        if !is_head {
            if let Some((_, mode_raw)) = attrs
                .iter()
                .find(|(k, _)| k == "shadowrootmode" || k == "shadowroot")
            {
                let sm = if mode_raw.trim().eq_ignore_ascii_case("closed") {
                    ShadowMode::Closed
                } else {
                    ShadowMode::Open
                };
                if let Some(host) = self.current_node() {
                    if let Ok(sr_id) = self.doc.attach_shadow(host, sm) {
                        self.open_elements.push(sr_id);
                        self.active_fmt.push(ActiveFmtEntry::Marker);
                        self.frameset_ok = false;
                        self.mode = InsertionMode::InTemplate;
                        self.template_modes.push(InsertionMode::InTemplate);
                        return;
                    }
                }
            }
        }
        let tpl = self.insert_html_elem("template", attrs, true);
        let _ = self.doc.ensure_template_content(tpl);
        self.active_fmt.push(ActiveFmtEntry::Marker);
        self.frameset_ok = false;
        self.mode = InsertionMode::InTemplate;
        self.template_modes.push(InsertionMode::InTemplate);
    }

    pub(crate) fn close_template_elem(&mut self) {
        if !self.in_template_on_stack() {
            return;
        }
        self.generate_implied_end_tags(None, true);
        while let Some(nid) = self.open_elements.pop() {
            if let Some(DomNodeRole::ShadowRoot { host, .. }) =
                self.doc.node(nid).map(|n| n.node_role)
            {
                assign_slots(&mut self.doc, host);
                break;
            }
            if self.is_html_tag(nid, "template") {
                break;
            }
        }
        self.clear_active_fmt_to_marker();
        let _ = self.template_modes.pop();
        self.reset_insertion_mode();
    }

    pub(crate) fn merge_attrs_if_absent(&mut self, nid: NodeId, attrs: &[(String, String)]) {
        for (k, v) in attrs {
            if !self.doc.has_attr(nid, k) {
                let _ = self.doc.set_attr(nid, k, v);
            }
        }
    }

    pub(crate) fn generate_implied_end_tags(&mut self, except: Option<&str>, thorough: bool) {
        while let Some(nid) = self.current_node() {
            if self.ns_of(nid) == HtmlNamespace::Html {
                let tag = self.tag_of(nid);
                if Some(tag) != except && is_implied_end_tag(tag, thorough) {
                    let _ = self.open_elements.pop();
                    continue;
                }
            }
            break;
        }
    }

    pub(crate) fn pop_until_html(&mut self, target: &str) {
        while let Some(nid) = self.open_elements.pop() {
            if self.is_html_tag(nid, target) {
                break;
            }
        }
    }

    pub(crate) fn pop_until_html_any(&mut self, targets: &[&str]) {
        while let Some(nid) = self.open_elements.pop() {
            if self.ns_of(nid) == HtmlNamespace::Html && targets.iter().any(|&t| self.tag_of(nid) == t) {
                break;
            }
        }
    }

    pub(crate) fn clear_stack_to(&mut self, targets: &[&str]) {
        while let Some(nid) = self.current_node() {
            if self.ns_of(nid) == HtmlNamespace::Html
                && (targets.iter().any(|&t| self.tag_of(nid) == t)
                    || self.tag_of(nid) == "template"
                    || self.tag_of(nid) == "html")
            {
                break;
            }
            if self.doc.is_shadow_root(nid) {
                break;
            }
            let _ = self.open_elements.pop();
        }
    }

    pub(crate) fn close_p_element(&mut self) {
        self.generate_implied_end_tags(Some("p"), false);
        self.pop_until_html("p");
    }

    pub(crate) fn reset_insertion_mode(&mut self) {
        let len = self.open_elements.len();
        for idx in (0..len).rev() {
            let mut node = self.open_elements[idx];
            let last = idx == 0;
            if last && self.opts.is_fragment {
                if let Some(ctx) = self.context_elem {
                    node = ctx;
                }
            }
            if self.doc.is_shadow_root(node) {
                self.mode = self
                    .template_modes
                    .last()
                    .copied()
                    .unwrap_or(InsertionMode::InBody);
                return;
            }
            if self.ns_of(node) != HtmlNamespace::Html {
                continue;
            }
            match self.tag_of(node) {
                "select" => {
                    let mut p = idx;
                    while p > 0 {
                        p -= 1;
                        let anc = self.open_elements[p];
                        if self.is_html_tag(anc, "template") {
                            break;
                        }
                        if self.is_html_tag(anc, "table") {
                            self.mode = InsertionMode::InSelectInTable;
                            return;
                        }
                    }
                    self.mode = InsertionMode::InSelect;
                    return;
                }
                "td" | "th" if !last => {
                    self.mode = InsertionMode::InCell;
                    return;
                }
                "tr" => {
                    self.mode = InsertionMode::InRow;
                    return;
                }
                "tbody" | "thead" | "tfoot" => {
                    self.mode = InsertionMode::InTableBody;
                    return;
                }
                "caption" => {
                    self.mode = InsertionMode::InCaption;
                    return;
                }
                "colgroup" => {
                    self.mode = InsertionMode::InColumnGroup;
                    return;
                }
                "table" => {
                    self.mode = InsertionMode::InTable;
                    return;
                }
                "template" => {
                    self.mode = self
                        .template_modes
                        .last()
                        .copied()
                        .unwrap_or(InsertionMode::InTemplate);
                    return;
                }
                "head" if !last => {
                    self.mode = InsertionMode::InHead;
                    return;
                }
                "body" => {
                    self.mode = InsertionMode::InBody;
                    return;
                }
                "frameset" => {
                    self.mode = InsertionMode::InFrameset;
                    return;
                }
                "html" => {
                    self.mode = if self.head_element.is_none() {
                        InsertionMode::BeforeHead
                    } else {
                        InsertionMode::AfterHead
                    };
                    return;
                }
                _ if last => {
                    self.mode = InsertionMode::InBody;
                    return;
                }
                _ => {}
            }
        }
        self.mode = InsertionMode::InBody;
    }

    pub(crate) fn push_active_fmt(
        &mut self,
        node_id: NodeId,
        tag: &str,
        attrs: Vec<(String, String)>,
    ) {
        let mut sorted = attrs.clone();
        crate::util_sort::sort_stable(&mut sorted);
        let mut match_indices = Vec::new();
        for (i, entry) in self.active_fmt.iter().enumerate().rev() {
            match entry {
                ActiveFmtEntry::Marker => break,
                ActiveFmtEntry::Element {
                    tag: t,
                    attrs: a,
                    ns,
                    ..
                } if *ns == HtmlNamespace::Html && t == tag => {
                    let mut ea = a.clone();
                    crate::util_sort::sort_stable(&mut ea);
                    if ea == sorted {
                        match_indices.push(i);
                    }
                }
                ActiveFmtEntry::Element { .. } => {}
            }
        }
        if match_indices.len() >= 3 {
            if let Some(&oldest) = match_indices.last() {
                self.active_fmt.remove(oldest);
            }
        }
        self.active_fmt.push(ActiveFmtEntry::Element {
            node_id,
            tag: tag.to_string(),
            attrs,
            ns: HtmlNamespace::Html,
        });
    }

    pub(crate) fn clear_active_fmt_to_marker(&mut self) {
        while let Some(entry) = self.active_fmt.pop() {
            if matches!(entry, ActiveFmtEntry::Marker) {
                break;
            }
        }
    }

    pub(crate) fn has_active_fmt_tag(&self, tag: &str) -> Option<NodeId> {
        for entry in self.active_fmt.iter().rev() {
            match entry {
                ActiveFmtEntry::Marker => return None,
                ActiveFmtEntry::Element { node_id, tag: t, .. } if t == tag => return Some(*node_id),
                ActiveFmtEntry::Element { .. } => {}
            }
        }
        None
    }

    pub(crate) fn remove_from_active_fmt_and_stack(&mut self, nid: NodeId) {
        self.active_fmt
            .retain(|e| !matches!(e, ActiveFmtEntry::Element { node_id, .. } if *node_id == nid));
        self.open_elements.retain(|&id| id != nid);
    }

    pub(crate) fn reconstruct_active_fmt(&mut self) {
        if self.active_fmt.is_empty() {
            return;
        }
        let last = self.active_fmt.len() - 1;
        match &self.active_fmt[last] {
            ActiveFmtEntry::Marker => return,
            ActiveFmtEntry::Element { node_id, .. } if self.open_elements.contains(node_id) => {
                return;
            }
            _ => {}
        }
        let mut entry_idx = last;
        loop {
            if entry_idx == 0 {
                break;
            }
            entry_idx -= 1;
            match &self.active_fmt[entry_idx] {
                ActiveFmtEntry::Marker => {
                    entry_idx += 1;
                    break;
                }
                ActiveFmtEntry::Element { node_id, .. } if self.open_elements.contains(node_id) => {
                    entry_idx += 1;
                    break;
                }
                _ => {}
            }
        }
        for idx in entry_idx..self.active_fmt.len() {
            let ActiveFmtEntry::Element {
                tag, attrs, ns, ..
            } = self.active_fmt[idx].clone()
            else {
                continue;
            };
            let eid = self.create_and_insert_elem(&tag, ns, &attrs, true);
            if let ActiveFmtEntry::Element { node_id, .. } = &mut self.active_fmt[idx] {
                *node_id = eid;
            }
        }
    }

    fn detach_from_parent(&mut self, child: NodeId) {
        if let Some(pid) = self.doc.node(child).and_then(|n| n.parent) {
            let _ = self.doc.remove_child(pid, child);
        }
    }

    pub(crate) fn run_adoption_agency(&mut self, subject: &str) -> bool {
        if self
            .current_node()
            .is_some_and(|nid| self.is_html_tag(nid, subject))
            && self.has_active_fmt_tag(subject).is_none()
        {
            let _ = self.open_elements.pop();
            return true;
        }
        for _ in 0..8 {
            let Some(fmt_af_idx) = self.active_fmt.iter().enumerate().rev().find_map(|(i, e)| {
                match e {
                    ActiveFmtEntry::Marker => None,
                    ActiveFmtEntry::Element { tag, .. } if tag == subject => Some(i),
                    _ => None,
                }
            }) else {
                return false;
            };
            let hit_marker_first = self.active_fmt[fmt_af_idx..]
                .iter()
                .any(|e| matches!(e, ActiveFmtEntry::Marker));
            if hit_marker_first {
                return false;
            }
            let ActiveFmtEntry::Element {
                node_id: fmt_id,
                tag: fmt_tag,
                attrs: fmt_attrs,
                ns: fmt_ns,
            } = self.active_fmt[fmt_af_idx].clone()
            else {
                return false;
            };
            let Some(fmt_pos) = self.open_elements.iter().position(|&id| id == fmt_id) else {
                self.active_fmt.remove(fmt_af_idx);
                return true;
            };
            if !self.in_scope(subject) {
                return true;
            }
            let fb_pos = self
                .open_elements
                .iter()
                .enumerate()
                .skip(fmt_pos + 1)
                .find_map(|(i, &nid)| is_special_tag(self.ns_of(nid), self.tag_of(nid)).then_some(i));
            let Some(fb_idx) = fb_pos else {
                self.open_elements.truncate(fmt_pos);
                self.active_fmt.remove(fmt_af_idx);
                return true;
            };
            let fb_id = self.open_elements[fb_idx];
            let common_anc = self.open_elements[fmt_pos.saturating_sub(1)];
            let mut bookmark = fmt_af_idx;
            let mut node_idx = fb_idx;
            let mut last_node = fb_id;
            let mut inner = 0usize;

            loop {
                inner += 1;
                if node_idx == 0 {
                    break;
                }
                node_idx -= 1;
                let mut node = self.open_elements[node_idx];
                if node == fmt_id {
                    break;
                }
                let mut af_pos = self.active_fmt.iter().position(|e| {
                    matches!(e, ActiveFmtEntry::Element { node_id, .. } if *node_id == node)
                });
                if inner > 3 {
                    if let Some(ap) = af_pos {
                        self.active_fmt.remove(ap);
                        if ap < bookmark {
                            bookmark = bookmark.saturating_sub(1);
                        }
                        af_pos = None;
                    }
                }
                let Some(ap) = af_pos else {
                    self.open_elements.remove(node_idx);
                    continue;
                };
                let ActiveFmtEntry::Element {
                    tag: nt,
                    attrs: na,
                    ns: nns,
                    ..
                } = self.active_fmt[ap].clone()
                else {
                    continue;
                };
                let new_el = self.doc.create_element_ns(&nt, nns, nns != HtmlNamespace::Html);
                for (k, v) in &na {
                    let _ = self.doc.set_attr(new_el, k, v);
                }
                if let ActiveFmtEntry::Element { node_id, .. } = &mut self.active_fmt[ap] {
                    *node_id = new_el;
                }
                self.open_elements[node_idx] = new_el;
                node = new_el;
                if last_node == fb_id {
                    bookmark = ap + 1;
                }
                self.detach_from_parent(last_node);
                let _ = self.doc.append_child(node, last_node);
                last_node = node;
            }

            self.detach_from_parent(last_node);
            let (ins_parent, ins_before) = self.appropriate_insert_place(Some(common_anc));
            self.insert_node_at(last_node, ins_parent, ins_before);

            let new_fmt = self
                .doc
                .create_element_ns(&fmt_tag, fmt_ns, fmt_ns != HtmlNamespace::Html);
            for (k, v) in &fmt_attrs {
                let _ = self.doc.set_attr(new_fmt, k, v);
            }
            let fb_kids = self
                .doc
                .node(fb_id)
                .map(|n| n.children.clone())
                .unwrap_or_default();
            for kid in fb_kids {
                self.detach_from_parent(kid);
                let _ = self.doc.append_child(new_fmt, kid);
            }
            let _ = self.doc.append_child(fb_id, new_fmt);

            let cur_fmt_af = self.active_fmt.iter().position(|e| {
                matches!(e, ActiveFmtEntry::Element { node_id, .. } if *node_id == fmt_id)
            });
            if let Some(cf) = cur_fmt_af {
                self.active_fmt.remove(cf);
                if cf < bookmark {
                    bookmark = bookmark.saturating_sub(1);
                }
            }
            let ins_af = bookmark.min(self.active_fmt.len());
            self.active_fmt.insert(
                ins_af,
                ActiveFmtEntry::Element {
                    node_id: new_fmt,
                    tag: fmt_tag,
                    attrs: fmt_attrs,
                    ns: fmt_ns,
                },
            );
            if let Some(cur_fb_pos) = self.open_elements.iter().position(|&id| id == fb_id) {
                self.open_elements.insert(cur_fb_pos + 1, new_fmt);
            }
            self.open_elements.retain(|&id| id != fmt_id);
        }
        true
    }

    pub(crate) fn finalize_script_node(&mut self, sid: NodeId) {
        if !self.opts.collect_scripts || self.opts.is_fragment {
            return;
        }
        let raw_body = self.doc.text_content(sid);
        let in_tpl = self.doc.is_in_inert_template(sid);
        let attrs: Vec<(String, String)> = self
            .doc
            .element(sid)
            .map(|e| {
                e.attrs
                    .iter()
                    .map(|a| (a.name.clone(), a.value.clone()))
                    .collect()
            })
            .unwrap_or_default();
        let is_module = attrs.iter().any(|(k, v)| {
            k == "type" && v.trim().eq_ignore_ascii_case("module")
        });
        if (!is_allowed_script_attrs(&attrs) && !is_module) || in_tpl {
            return;
        }
        let has_src = attrs.iter().any(|(k, _)| k == "src");
        let has_async = attrs.iter().any(|(k, _)| k == "async");
        let exec_mode = if is_module {
            if has_async { ScriptExecMode::Async } else { ScriptExecMode::Defer }
        } else if has_src && has_async {
            ScriptExecMode::Async
        } else if has_src && attrs.iter().any(|(k, _)| k == "defer") {
            ScriptExecMode::Defer
        } else {
            ScriptExecMode::Classic
        };
        if has_src {
            if let Some(clean_src) = self.doc.get_attr(sid, "src").map(str::trim).filter(|s| !s.is_empty()) {
                self.doc.script_tags.push(ScriptTag::External(clean_src.to_string()));
                self.doc.script_exec_modes.push(exec_mode);
            }
        } else if !raw_body.trim().is_empty() {
            self.doc.scripts.push(raw_body.clone());
            self.doc.script_tags.push(ScriptTag::Inline(raw_body));
            self.doc.script_exec_modes.push(exec_mode);
            self.doc.stats.script_blocks = self.doc.stats.script_blocks.saturating_add(1);
            if self.opts.omit_exec_script_text {
                let kids = self.doc.node(sid).map(|n| n.children.clone()).unwrap_or_default();
                for kid in kids.into_iter().rev() {
                    let _ = self.doc.remove_child(sid, kid);
                    if self.doc.nodes.last().map(|n| n.id) == Some(kid) {
                        self.doc.nodes.pop();
                    } else if let Some(NodeKind::Text(ref mut t)) =
                        self.doc.nodes.get_mut(kid).map(|n| &mut n.kind)
                    {
                        t.clear();
                    }
                }
            }
        }
    }

    pub(crate) fn finalize_style_node(&mut self, st_id: NodeId) {
        let raw_body = self.doc.text_content(st_id);
        if raw_body.trim().is_empty() {
            return;
        }
        if self.doc.is_in_inert_template(st_id) {
            if let Some(el) = self.doc.element_mut(st_id) {
                el.value = raw_body;
            }
        } else if let Some(sr_id) = shadow_root_ancestor(&self.doc, st_id) {
            self.doc.shadow_styles.push((sr_id, raw_body));
        } else {
            self.doc.styles.push(raw_body);
            self.doc.styles_in_dom = true;
        }
    }

    pub(crate) fn finish(mut self) -> Document {
        if let Some(frag_html) = self.frag_root_html {
            let kids = self
                .doc
                .node(frag_html)
                .map(|n| n.children.clone())
                .unwrap_or_default();
            for kid in kids {
                let _ = self.doc.remove_child(frag_html, kid);
                let _ = self.doc.append_child(self.doc.root, kid);
            }
        }
        sync_form_controls(&mut self.doc);
        self.doc
    }
}
