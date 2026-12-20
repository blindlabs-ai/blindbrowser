//! WHATWG Section 13.2.6 table, select, template, frameset, after-body, and foreign modes.

use crate::html5_entities::replace_nul_fffd;
use crate::dom::html5_tokenizer::{Html5TokState, Html5Token};
use crate::html_dom::{HtmlNamespace, NodeId};

use super::html5_tree_state::{
    is_html_ws_str, split_leading_html_ws, ActiveFmtEntry, InsertionMode, TreeBuilder,
};

fn is_mathml_text_int_point(ns: HtmlNamespace, tag: &str) -> bool {
    ns == HtmlNamespace::MathMl && matches!(tag, "mi" | "mo" | "mn" | "ms" | "mtext")
}

fn is_html_int_point(tb: &TreeBuilder, nid: NodeId) -> bool {
    let ns = tb.ns_of(nid);
    let tag = tb.tag_of(nid);
    match ns {
        HtmlNamespace::Svg => matches!(tag, "foreignObject" | "desc" | "title"),
        HtmlNamespace::MathMl => {
            tag == "annotation-xml"
                && tb.doc.get_attr(nid, "encoding").is_some_and(|enc| {
                    enc.eq_ignore_ascii_case("text/html")
                        || enc.eq_ignore_ascii_case("application/xhtml+xml")
                })
        }
        HtmlNamespace::Html => false,
    }
}

fn is_foreign_breakout_tag(low: &str) -> bool {
    matches!(
        low,
        "b" | "big"
            | "blockquote"
            | "body"
            | "br"
            | "center"
            | "code"
            | "dd"
            | "div"
            | "dl"
            | "dt"
            | "em"
            | "embed"
            | "h1"
            | "h2"
            | "h3"
            | "h4"
            | "h5"
            | "h6"
            | "head"
            | "hr"
            | "i"
            | "img"
            | "li"
            | "listing"
            | "menu"
            | "meta"
            | "nobr"
            | "ol"
            | "p"
            | "pre"
            | "ruby"
            | "s"
            | "small"
            | "span"
            | "strong"
            | "strike"
            | "sub"
            | "sup"
            | "table"
            | "tt"
            | "u"
            | "ul"
            | "var"
    )
}

impl TreeBuilder {
    pub(crate) fn should_use_foreign_content(&self, tok: &Html5Token) -> bool {
        let Some(adj) = self.adjusted_current_node() else {
            return false;
        };
        let ns = self.ns_of(adj);
        if ns == HtmlNamespace::Html {
            return false;
        }
        let tag = self.tag_of(adj);
        if is_mathml_text_int_point(ns, tag) {
            match tok {
                Html5Token::StartTag { name, .. }
                    if name != "mglyph" && name != "malignmark" =>
                {
                    return false;
                }
                Html5Token::Character(_) => return false,
                _ => {}
            }
        }
        if ns == HtmlNamespace::MathMl && tag == "annotation-xml" {
            if let Html5Token::StartTag { name, .. } = tok {
                if name == "svg" {
                    return false;
                }
            }
        }
        if is_html_int_point(self, adj)
            && matches!(tok, Html5Token::StartTag { .. } | Html5Token::Character(_))
        {
            return false;
        }
        true
    }

    pub(crate) fn step_foreign_content(&mut self, tok: Html5Token) -> Option<Html5Token> {
        match tok {
            Html5Token::Character(s) => {
                let clean = replace_nul_fffd(&s);
                if !is_html_ws_str(&clean) {
                    self.frameset_ok = false;
                }
                self.insert_chars(&clean);
                None
            }
            Html5Token::Comment(c) => {
                self.insert_comment(&c, false);
                None
            }
            Html5Token::Doctype { .. } | Html5Token::ProcessingInstruction(_) => None,
            Html5Token::StartTag {
                name,
                attrs,
                self_closing,
            } => {
                let font_break = name == "font"
                    && attrs
                        .iter()
                        .any(|(k, _)| matches!(k.as_str(), "color" | "face" | "size"));
                if is_foreign_breakout_tag(&name) || font_break {
                    if self.opts.is_fragment && self.open_elements.len() == 1 {
                        return self.step_html_mode(Html5Token::StartTag {
                            name,
                            attrs,
                            self_closing,
                        });
                    }
                    while self.open_elements.len() > 1 {
                        let _ = self.open_elements.pop();
                        let Some(cur) = self.current_node() else {
                            break;
                        };
                        if self.ns_of(cur) == HtmlNamespace::Html
                            || is_html_int_point(self, cur)
                            || is_mathml_text_int_point(self.ns_of(cur), self.tag_of(cur))
                        {
                            break;
                        }
                    }
                    return Some(Html5Token::StartTag {
                        name,
                        attrs,
                        self_closing,
                    });
                }
                let cur_ns = self
                    .adjusted_current_node()
                    .map_or(HtmlNamespace::Svg, |id| self.ns_of(id));
                let final_tag = if cur_ns == HtmlNamespace::Svg {
                    crate::html5_tree::adjust_svg_tag_name(&name).unwrap_or(&name)
                } else {
                    name.as_str()
                };
                let _ = self.create_and_insert_elem(final_tag, cur_ns, &attrs, !self_closing);
                None
            }
            Html5Token::EndTag { name } => {
                if name == "script"
                    && self
                        .current_node()
                        .is_some_and(|id| self.ns_of(id) == HtmlNamespace::Svg && self.tag_of(id) == "script")
                {
                    let _ = self.open_elements.pop();
                    return None;
                }
                let mut pos = self.open_elements.len();
                let mut first = true;
                while pos > 1 {
                    pos -= 1;
                    let nid = self.open_elements[pos];
                    if !first && self.ns_of(nid) == HtmlNamespace::Html {
                        return self.step_html_mode(Html5Token::EndTag { name });
                    }
                    first = false;
                    if self.tag_of(nid).eq_ignore_ascii_case(&name) {
                        self.open_elements.truncate(pos);
                        return None;
                    }
                }
                if self.opts.is_fragment && self.open_elements.len() == 1 {
                    return self.step_html_mode(Html5Token::EndTag { name });
                }
                None
            }
        }
    }

    pub(crate) fn step_in_table(&mut self, tok: Html5Token) -> Option<Html5Token> {
        let on_table_struct = self.current_node().is_some_and(|nid| {
            self.ns_of(nid) == HtmlNamespace::Html
                && matches!(
                    self.tag_of(nid),
                    "table" | "tbody" | "tfoot" | "thead" | "tr"
                )
        });
        match tok {
            Html5Token::Character(_) if on_table_struct => {
                self.pending_table_chars.clear();
                self.original_mode = self.mode;
                self.mode = InsertionMode::InTableText;
                Some(tok)
            }
            Html5Token::Comment(c) => {
                self.insert_comment(&c, false);
                None
            }
            Html5Token::Doctype { .. } => None,
            Html5Token::StartTag {
                ref name,
                ref attrs,
                ..
            } => match name.as_str() {
                "caption" => {
                    self.clear_stack_to(&["table"]);
                    self.active_fmt.push(ActiveFmtEntry::Marker);
                    let _ = self.insert_html_elem("caption", attrs, true);
                    self.mode = InsertionMode::InCaption;
                    None
                }
                "colgroup" => {
                    self.clear_stack_to(&["table"]);
                    let _ = self.insert_html_elem("colgroup", attrs, true);
                    self.mode = InsertionMode::InColumnGroup;
                    None
                }
                "col" => {
                    self.clear_stack_to(&["table"]);
                    let _ = self.insert_html_elem("colgroup", &[], true);
                    self.mode = InsertionMode::InColumnGroup;
                    Some(tok)
                }
                "tbody" | "tfoot" | "thead" => {
                    self.clear_stack_to(&["table"]);
                    let _ = self.insert_html_elem(name, attrs, true);
                    self.mode = InsertionMode::InTableBody;
                    None
                }
                "td" | "th" | "tr" => {
                    self.clear_stack_to(&["table"]);
                    let _ = self.insert_html_elem("tbody", &[], true);
                    self.mode = InsertionMode::InTableBody;
                    Some(tok)
                }
                "table" => {
                    if self.in_table_scope("table") {
                        self.pop_until_html("table");
                        self.reset_insertion_mode();
                        Some(tok)
                    } else {
                        None
                    }
                }
                "style" | "script" | "template" => self.step_in_head(tok),
                "input"
                    if attrs.iter().any(|(k, v)| {
                        k == "type" && v.eq_ignore_ascii_case("hidden")
                    }) =>
                {
                    let _ = self.insert_html_elem("input", attrs, false);
                    None
                }
                "form" => {
                    if !self.in_template_on_stack() && self.form_element.is_none() {
                        let fid = self.insert_html_elem("form", attrs, false);
                        self.form_element = Some(fid);
                    }
                    None
                }
                _ => self.foster_in_body(tok),
            },
            Html5Token::EndTag { ref name } => match name.as_str() {
                "table" => {
                    if self.in_table_scope("table") {
                        self.pop_until_html("table");
                        self.reset_insertion_mode();
                    }
                    None
                }
                "body" | "caption" | "col" | "colgroup" | "html" | "tbody" | "td" | "tfoot"
                | "th" | "thead" | "tr" => None,
                "template" => self.step_in_head(tok),
                _ => self.foster_in_body(tok),
            },
            _ => self.foster_in_body(tok),
        }
    }

    fn foster_in_body(&mut self, tok: Html5Token) -> Option<Html5Token> {
        self.foster_parenting = true;
        let out = self.step_in_body(tok);
        self.foster_parenting = false;
        out
    }

    pub(crate) fn step_in_table_text(&mut self, tok: Html5Token) -> Option<Html5Token> {
        if let Html5Token::Character(s) = tok {
            let clean = replace_nul_fffd(&s);
            self.pending_table_chars.push_str(&clean);
            return None;
        }
        let pending = std::mem::take(&mut self.pending_table_chars);
        if !pending.is_empty() {
            if is_html_ws_str(&pending) {
                self.insert_chars(&pending);
            } else {
                self.foster_parenting = true;
                let _ = self.step_in_body(Html5Token::Character(pending));
                self.foster_parenting = false;
            }
        }
        self.mode = self.original_mode;
        Some(tok)
    }

    pub(crate) fn step_in_caption(&mut self, tok: Html5Token) -> Option<Html5Token> {
        let close_caption = |tb: &mut TreeBuilder| {
            if tb.in_table_scope("caption") {
                tb.generate_implied_end_tags(None, false);
                tb.pop_until_html("caption");
                tb.clear_active_fmt_to_marker();
                tb.mode = InsertionMode::InTable;
                true
            } else {
                false
            }
        };
        match &tok {
            Html5Token::EndTag { name } if name == "caption" => {
                let _ = close_caption(self);
                None
            }
            Html5Token::StartTag { name, .. }
                if matches!(
                    name.as_str(),
                    "caption" | "col" | "colgroup" | "tbody" | "td" | "tfoot" | "th" | "thead"
                        | "tr"
                ) =>
            {
                if close_caption(self) {
                    Some(tok)
                } else {
                    None
                }
            }
            Html5Token::EndTag { name } if name == "table" => {
                if close_caption(self) {
                    Some(tok)
                } else {
                    None
                }
            }
            Html5Token::EndTag { name }
                if matches!(
                    name.as_str(),
                    "body" | "col" | "colgroup" | "html" | "tbody" | "td" | "tfoot" | "th"
                        | "thead" | "tr"
                ) =>
            {
                None
            }
            _ => self.step_in_body(tok),
        }
    }

    pub(crate) fn step_in_colgroup(&mut self, tok: Html5Token) -> Option<Html5Token> {
        let exit_colgroup = |tb: &mut TreeBuilder| {
            if tb.current_node().is_some_and(|n| tb.is_html_tag(n, "colgroup")) {
                let _ = tb.open_elements.pop();
                tb.mode = InsertionMode::InTable;
                true
            } else {
                false
            }
        };
        match tok {
            Html5Token::Character(s) => {
                let (ws, rest) = split_leading_html_ws(&s);
                if !ws.is_empty() {
                    self.insert_chars(ws);
                }
                if rest.is_empty() {
                    None
                } else if exit_colgroup(self) {
                    Some(Html5Token::Character(rest.to_string()))
                } else {
                    None
                }
            }
            Html5Token::Comment(c) => {
                self.insert_comment(&c, false);
                None
            }
            Html5Token::Doctype { .. } | Html5Token::ProcessingInstruction(_) => None,
            Html5Token::StartTag { ref name, .. } if name == "html" => self.step_in_body(tok),
            Html5Token::StartTag { ref attrs, ref name, .. } if name == "col" => {
                let _ = self.insert_html_elem("col", attrs, false);
                None
            }
            Html5Token::StartTag { ref name, .. } if name == "template" => self.step_in_head(tok),
            Html5Token::EndTag { ref name } if name == "template" => self.step_in_head(tok),
            Html5Token::EndTag { ref name } if name == "colgroup" => {
                let _ = exit_colgroup(self);
                None
            }
            Html5Token::EndTag { ref name } if name == "col" => None,
            other => {
                if exit_colgroup(self) {
                    Some(other)
                } else {
                    None
                }
            }
        }
    }

    pub(crate) fn step_in_table_body(&mut self, tok: Html5Token) -> Option<Html5Token> {
        match &tok {
            Html5Token::StartTag { name, attrs, .. } if name == "tr" => {
                self.clear_stack_to(&["tbody", "tfoot", "thead"]);
                let _ = self.insert_html_elem("tr", attrs, true);
                self.mode = InsertionMode::InRow;
                None
            }
            Html5Token::StartTag { name, .. } if matches!(name.as_str(), "th" | "td") => {
                self.clear_stack_to(&["tbody", "tfoot", "thead"]);
                let _ = self.insert_html_elem("tr", &[], true);
                self.mode = InsertionMode::InRow;
                Some(tok)
            }
            Html5Token::EndTag { name } if matches!(name.as_str(), "tbody" | "tfoot" | "thead") => {
                if self.in_table_scope(name) {
                    self.clear_stack_to(&["tbody", "tfoot", "thead"]);
                    let _ = self.open_elements.pop();
                    self.mode = InsertionMode::InTable;
                }
                None
            }
            Html5Token::StartTag { name, .. }
                if matches!(
                    name.as_str(),
                    "caption" | "col" | "colgroup" | "tbody" | "tfoot" | "thead"
                ) =>
            {
                if self.in_table_scope("tbody")
                    || self.in_table_scope("thead")
                    || self.in_table_scope("tfoot")
                {
                    self.clear_stack_to(&["tbody", "tfoot", "thead"]);
                    let _ = self.open_elements.pop();
                    self.mode = InsertionMode::InTable;
                    Some(tok)
                } else {
                    None
                }
            }
            Html5Token::EndTag { name } if name == "table" => {
                if self.in_table_scope("tbody")
                    || self.in_table_scope("thead")
                    || self.in_table_scope("tfoot")
                {
                    self.clear_stack_to(&["tbody", "tfoot", "thead"]);
                    let _ = self.open_elements.pop();
                    self.mode = InsertionMode::InTable;
                    Some(tok)
                } else {
                    None
                }
            }
            Html5Token::EndTag { name }
                if matches!(
                    name.as_str(),
                    "body" | "caption" | "col" | "colgroup" | "html" | "td" | "th" | "tr"
                ) =>
            {
                None
            }
            _ => self.step_in_table(tok),
        }
    }

    pub(crate) fn step_in_row(&mut self, tok: Html5Token) -> Option<Html5Token> {
        match &tok {
            Html5Token::StartTag { name, attrs, .. } if matches!(name.as_str(), "th" | "td") => {
                self.clear_stack_to(&["tr"]);
                let _ = self.insert_html_elem(name, attrs, true);
                self.mode = InsertionMode::InCell;
                self.active_fmt.push(ActiveFmtEntry::Marker);
                None
            }
            Html5Token::EndTag { name } if name == "tr" => {
                if self.in_table_scope("tr") {
                    self.clear_stack_to(&["tr"]);
                    let _ = self.open_elements.pop();
                    self.mode = InsertionMode::InTableBody;
                }
                None
            }
            Html5Token::StartTag { name, .. }
                if matches!(
                    name.as_str(),
                    "caption" | "col" | "colgroup" | "tbody" | "tfoot" | "thead" | "tr"
                ) =>
            {
                if self.in_table_scope("tr") {
                    self.clear_stack_to(&["tr"]);
                    let _ = self.open_elements.pop();
                    self.mode = InsertionMode::InTableBody;
                    Some(tok)
                } else {
                    None
                }
            }
            Html5Token::EndTag { name } if name == "table" => {
                if self.in_table_scope("tr") {
                    self.clear_stack_to(&["tr"]);
                    let _ = self.open_elements.pop();
                    self.mode = InsertionMode::InTableBody;
                    Some(tok)
                } else {
                    None
                }
            }
            Html5Token::EndTag { name } if matches!(name.as_str(), "tbody" | "tfoot" | "thead") => {
                if self.in_table_scope(name) && self.in_table_scope("tr") {
                    self.clear_stack_to(&["tr"]);
                    let _ = self.open_elements.pop();
                    self.mode = InsertionMode::InTableBody;
                    Some(tok)
                } else {
                    None
                }
            }
            Html5Token::EndTag { name }
                if matches!(name.as_str(), "body" | "caption" | "col" | "colgroup" | "html" | "td" | "th") =>
            {
                None
            }
            _ => self.step_in_table(tok),
        }
    }

    fn close_cell(&mut self) {
        self.generate_implied_end_tags(None, false);
        self.pop_until_html_any(&["td", "th"]);
        self.clear_active_fmt_to_marker();
        self.mode = InsertionMode::InRow;
    }

    pub(crate) fn step_in_cell(&mut self, tok: Html5Token) -> Option<Html5Token> {
        match &tok {
            Html5Token::EndTag { name } if matches!(name.as_str(), "td" | "th") => {
                if self.in_table_scope(name) {
                    self.generate_implied_end_tags(None, false);
                    self.pop_until_html(name);
                    self.clear_active_fmt_to_marker();
                    self.mode = InsertionMode::InRow;
                }
                None
            }
            Html5Token::StartTag { name, .. }
                if matches!(
                    name.as_str(),
                    "caption" | "col" | "colgroup" | "tbody" | "td" | "tfoot" | "th" | "thead"
                        | "tr"
                ) =>
            {
                if self.in_table_scope("td") || self.in_table_scope("th") {
                    self.close_cell();
                    Some(tok)
                } else {
                    None
                }
            }
            Html5Token::EndTag { name }
                if matches!(name.as_str(), "body" | "caption" | "col" | "colgroup" | "html") =>
            {
                None
            }
            Html5Token::EndTag { name }
                if matches!(name.as_str(), "table" | "tbody" | "tfoot" | "thead" | "tr") =>
            {
                if self.in_table_scope(name) {
                    self.close_cell();
                    Some(tok)
                } else {
                    None
                }
            }
            _ => self.step_in_body(tok),
        }
    }

    pub(crate) fn step_in_select(&mut self, tok: Html5Token) -> Option<Html5Token> {
        match tok {
            Html5Token::Character(s) => {
                self.insert_chars(&s);
                None
            }
            Html5Token::Comment(c) => {
                self.insert_comment(&c, false);
                None
            }
            Html5Token::Doctype { .. } | Html5Token::ProcessingInstruction(_) => None,
            Html5Token::StartTag {
                ref name,
                ref attrs,
                ..
            } => match name.as_str() {
                "html" => self.step_in_body(tok),
                "option" => {
                    if self.current_node().is_some_and(|n| self.is_html_tag(n, "option")) {
                        let _ = self.open_elements.pop();
                    }
                    let _ = self.insert_html_elem("option", attrs, true);
                    None
                }
                "optgroup" => {
                    if self.current_node().is_some_and(|n| self.is_html_tag(n, "option")) {
                        let _ = self.open_elements.pop();
                    }
                    if self.current_node().is_some_and(|n| self.is_html_tag(n, "optgroup")) {
                        let _ = self.open_elements.pop();
                    }
                    let _ = self.insert_html_elem("optgroup", attrs, true);
                    None
                }
                "hr" => {
                    if self.current_node().is_some_and(|n| self.is_html_tag(n, "option")) {
                        let _ = self.open_elements.pop();
                    }
                    if self.current_node().is_some_and(|n| self.is_html_tag(n, "optgroup")) {
                        let _ = self.open_elements.pop();
                    }
                    let _ = self.insert_html_elem("hr", attrs, false);
                    None
                }
                "select" => {
                    if self.in_select_scope("select") {
                        self.pop_until_html("select");
                        self.reset_insertion_mode();
                    }
                    None
                }
                "input" | "keygen" | "textarea" => {
                    if self.in_select_scope("select") {
                        self.pop_until_html("select");
                        self.reset_insertion_mode();
                        Some(tok)
                    } else {
                        None
                    }
                }
                "script" | "template" => self.step_in_head(tok),
                _ => None,
            },
            Html5Token::EndTag { ref name } => match name.as_str() {
                "optgroup" => {
                    let len = self.open_elements.len();
                    if len >= 2
                        && self.is_html_tag(self.open_elements[len - 1], "option")
                        && self.is_html_tag(self.open_elements[len - 2], "optgroup")
                    {
                        let _ = self.open_elements.pop();
                    }
                    if self.current_node().is_some_and(|n| self.is_html_tag(n, "optgroup")) {
                        let _ = self.open_elements.pop();
                    }
                    None
                }
                "option" => {
                    if self.current_node().is_some_and(|n| self.is_html_tag(n, "option")) {
                        let _ = self.open_elements.pop();
                    }
                    None
                }
                "select" => {
                    if self.in_select_scope("select") {
                        self.pop_until_html("select");
                        self.reset_insertion_mode();
                    }
                    None
                }
                "template" => self.step_in_head(tok),
                _ => None,
            },
        }
    }

    pub(crate) fn step_in_select_in_table(&mut self, tok: Html5Token) -> Option<Html5Token> {
        let is_tbl_break = match &tok {
            Html5Token::StartTag { name, .. } => matches!(
                name.as_str(),
                "caption" | "table" | "tbody" | "tfoot" | "thead" | "tr" | "td" | "th"
            ),
            Html5Token::EndTag { name } => matches!(
                name.as_str(),
                "caption" | "table" | "tbody" | "tfoot" | "thead" | "tr" | "td" | "th"
            ),
            _ => false,
        };
        if is_tbl_break {
            if let Html5Token::EndTag { name } = &tok {
                if !self.in_table_scope(name) {
                    return None;
                }
            }
            self.pop_until_html("select");
            self.reset_insertion_mode();
            Some(tok)
        } else {
            self.step_in_select(tok)
        }
    }

    pub(crate) fn step_in_template(&mut self, tok: Html5Token) -> Option<Html5Token> {
        match &tok {
            Html5Token::Character(_) | Html5Token::Comment(_) | Html5Token::Doctype { .. } => {
                self.step_in_body(tok)
            }
            Html5Token::StartTag { name, .. } => {
                let next_mode = match name.as_str() {
                    "base" | "basefont" | "bgsound" | "link" | "meta" | "noframes" | "script"
                    | "style" | "template" | "title" => return self.step_in_head(tok),
                    "caption" | "colgroup" | "tbody" | "tfoot" | "thead" => InsertionMode::InTable,
                    "col" => InsertionMode::InColumnGroup,
                    "tr" => InsertionMode::InTableBody,
                    "td" | "th" => InsertionMode::InRow,
                    _ => InsertionMode::InBody,
                };
                let _ = self.template_modes.pop();
                self.template_modes.push(next_mode);
                self.mode = next_mode;
                Some(tok)
            }
            Html5Token::EndTag { name } if name == "template" => self.step_in_head(tok),
            _ => None,
        }
    }

    pub(crate) fn step_after_body(&mut self, tok: Html5Token) -> Option<Html5Token> {
        match tok {
            Html5Token::Character(ref s) if is_html_ws_str(s) => self.step_in_body(tok),
            Html5Token::Comment(c) => {
                if let Some(&html_id) = self.open_elements.first() {
                    let cid = self.doc.create_comment(&c);
                    let _ = self.doc.append_child(html_id, cid);
                }
                None
            }
            Html5Token::Doctype { .. } | Html5Token::ProcessingInstruction(_) => None,
            Html5Token::StartTag { ref name, .. } if name == "html" => self.step_in_body(tok),
            Html5Token::EndTag { ref name } if name == "html" => {
                if !self.opts.is_fragment {
                    self.mode = InsertionMode::AfterAfterBody;
                }
                None
            }
            other => {
                self.mode = InsertionMode::InBody;
                Some(other)
            }
        }
    }

    pub(crate) fn step_in_frameset(&mut self, tok: Html5Token) -> Option<Html5Token> {
        match tok {
            Html5Token::Character(s) => {
                let ws: String = s.chars().filter(|&c| matches!(c, '\t' | '\n' | '\x0C' | ' ')).collect();
                if !ws.is_empty() {
                    self.insert_chars(&ws);
                }
                None
            }
            Html5Token::Comment(c) => {
                self.insert_comment(&c, false);
                None
            }
            Html5Token::Doctype { .. } | Html5Token::ProcessingInstruction(_) => None,
            Html5Token::StartTag { ref name, ref attrs, .. } => match name.as_str() {
                "html" => self.step_in_body(tok),
                "frameset" => {
                    let _ = self.insert_html_elem("frameset", attrs, true);
                    None
                }
                "frame" => {
                    let _ = self.insert_html_elem("frame", attrs, false);
                    None
                }
                "noframes" => self.step_in_head(tok),
                _ => None,
            },
            Html5Token::EndTag { ref name } if name == "frameset" => {
                if self.current_node().is_some_and(|n| !self.is_html_tag(n, "html")) {
                    let _ = self.open_elements.pop();
                    if !self.opts.is_fragment
                        && self.current_node().is_some_and(|n| !self.is_html_tag(n, "frameset"))
                    {
                        self.mode = InsertionMode::AfterFrameset;
                    }
                }
                None
            }
            _ => None,
        }
    }

    pub(crate) fn step_after_frameset(&mut self, tok: Html5Token) -> Option<Html5Token> {
        match tok {
            Html5Token::Character(s) => {
                let ws: String = s.chars().filter(|&c| matches!(c, '\t' | '\n' | '\x0C' | ' ')).collect();
                if !ws.is_empty() {
                    self.insert_chars(&ws);
                }
                None
            }
            Html5Token::Comment(c) => {
                self.insert_comment(&c, false);
                None
            }
            Html5Token::Doctype { .. } | Html5Token::ProcessingInstruction(_) => None,
            Html5Token::StartTag { ref name, .. } if name == "html" => self.step_in_body(tok),
            Html5Token::EndTag { ref name } if name == "html" => {
                self.mode = InsertionMode::AfterAfterFrameset;
                None
            }
            Html5Token::StartTag { ref name, .. } if name == "noframes" => self.step_in_head(tok),
            _ => None,
        }
    }

    pub(crate) fn step_after_after_body(&mut self, tok: Html5Token) -> Option<Html5Token> {
        match tok {
            Html5Token::Comment(c) => {
                self.insert_comment(&c, true);
                None
            }
            Html5Token::Doctype { .. } | Html5Token::ProcessingInstruction(_) => None,
            Html5Token::Character(ref s) if is_html_ws_str(s) => self.step_in_body(tok),
            Html5Token::StartTag { ref name, .. } if name == "html" => self.step_in_body(tok),
            other => {
                self.mode = InsertionMode::InBody;
                Some(other)
            }
        }
    }

    pub(crate) fn step_after_after_frameset(&mut self, tok: Html5Token) -> Option<Html5Token> {
        match tok {
            Html5Token::Comment(c) => {
                self.insert_comment(&c, true);
                None
            }
            Html5Token::Doctype { .. } | Html5Token::ProcessingInstruction(_) => None,
            Html5Token::Character(ref s) if is_html_ws_str(s) => self.step_in_body(tok),
            Html5Token::StartTag { ref name, .. } if name == "html" => self.step_in_body(tok),
            Html5Token::StartTag { ref name, .. } if name == "noframes" => self.step_in_head(tok),
            _ => None,
        }
    }

    pub(crate) fn switch_raw_text_mode(&mut self, state: Html5TokState) {
        self.cursor.set_state(state);
        self.original_mode = self.mode;
        self.mode = InsertionMode::Text;
    }
}
