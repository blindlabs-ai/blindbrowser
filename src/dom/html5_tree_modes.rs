//! HTML5 insertion modes (Initial..AfterHead, InBody, Text) and cursor driver.

use crate::html5_entities::is_html5_void_tag;
use crate::dom::html5_tokenizer::{Html5TokState, Html5Token};
use crate::html_dom::{Document, HtmlDoctype, HtmlNamespace};

use super::html5_tree_state::{
    is_formatting_tag, is_html_ws_str, is_special_tag, split_leading_html_ws, ActiveFmtEntry,
    InsertionMode, TreeBuilder,
};

const BLOCK_OPEN_CLOSE_P: &[&str] = &[
    "address", "article", "aside", "blockquote", "center", "details", "dialog", "dir", "div",
    "dl", "fieldset", "figcaption", "figure", "footer", "header", "hgroup", "main", "menu",
    "nav", "ol", "p", "search", "section", "summary", "ul",
];

const BLOCK_END_TAGS: &[&str] = &[
    "address", "article", "aside", "blockquote", "button", "center", "details", "dialog", "dir",
    "div", "dl", "fieldset", "figcaption", "figure", "footer", "header", "hgroup", "listing",
    "main", "menu", "nav", "ol", "pre", "search", "section", "summary", "ul",
];

const HEAD_META_TAGS: &[&str] = &[
    "base", "basefont", "bgsound", "link", "meta", "noframes", "script", "style", "template",
    "title",
];

const TABLE_ORPHAN_TAGS: &[&str] = &[
    "caption", "col", "colgroup", "frame", "head", "tbody", "td", "tfoot", "th", "thead", "tr",
];

fn is_quirky_doctype(
    force_quirks: bool,
    name: Option<&str>,
    pub_id: Option<&str>,
    sys_id: Option<&str>,
) -> bool {
    if force_quirks || name.is_none_or(|n| !n.eq_ignore_ascii_case("html")) {
        return true;
    }
    if let Some(p) = pub_id {
        let lp = p.to_ascii_lowercase();
        if lp.starts_with("-//w3c//dtd html 4.0")
            || lp.starts_with("-//w3c//dtd html 3.")
            || lp.starts_with("-//ietf//dtd html")
            || lp.starts_with("-//netscape")
            || lp.starts_with("-//microsoft")
            || lp.contains("quirk")
        {
            return true;
        }
    }
    let ibm_dtd = "http://www.ibm.com/data/dtd/v11/ibmxhtml1-transitional.dtd";
    sys_id.is_some_and(|s| s.eq_ignore_ascii_case(ibm_dtd))
}

impl TreeBuilder {
    /// Drives the pull-based tokenizer cursor to completion and returns the built `Document`.
    pub(crate) fn run(mut self) -> Document {
        loop {
            let allow_cdata = self
                .adjusted_current_node()
                .is_some_and(|nid| self.ns_of(nid) != HtmlNamespace::Html);
            self.cursor.set_allow_cdata(allow_cdata);
            let Some(tok) = self.cursor.next_token() else {
                break;
            };
            self.pump_token(tok);
        }
        self.handle_eof();
        self.finish()
    }

    fn pump_token(&mut self, initial: Html5Token) {
        let mut cur = Some(initial);
        for _ in 0..64 {
            let Some(tok) = cur else {
                break;
            };
            cur = self.process_token(tok);
        }
    }

    fn handle_eof(&mut self) {
        for _ in 0..16 {
            match self.mode {
                InsertionMode::InTableText => {
                    let _ = self.step_in_table_text(Html5Token::Comment(String::new()));
                }
                InsertionMode::Text => {
                    if let Some(nid) = self.open_elements.pop() {
                        if self.is_html_tag(nid, "script") {
                            self.finalize_script_node(nid);
                        } else if self.is_html_tag(nid, "style") {
                            self.finalize_style_node(nid);
                        }
                    }
                    self.mode = self.original_mode;
                }
                InsertionMode::InTemplate if self.in_template_on_stack() => {
                    self.close_template_elem();
                }
                InsertionMode::Initial => {
                    self.doc.quirks_mode = true;
                    self.mode = InsertionMode::BeforeHtml;
                }
                InsertionMode::BeforeHtml => {
                    self.materialize_root_html(&[]);
                    self.mode = InsertionMode::BeforeHead;
                }
                InsertionMode::BeforeHead => {
                    let hid = self.insert_html_elem("head", &[], true);
                    self.head_element = Some(hid);
                    self.mode = InsertionMode::InHead;
                }
                InsertionMode::InHead => {
                    let _ = self.open_elements.pop();
                    self.mode = InsertionMode::AfterHead;
                }
                InsertionMode::InHeadNoscript => {
                    let _ = self.open_elements.pop();
                    self.mode = InsertionMode::InHead;
                }
                InsertionMode::AfterHead => {
                    let _ = self.insert_html_elem("body", &[], true);
                    self.mode = InsertionMode::InBody;
                }
                _ => break,
            }
        }
    }

    fn try_skip_blocked(&mut self, tok: &Html5Token) -> bool {
        if let Some((ref btag, ref mut depth)) = self.skip_blocked {
            match tok {
                Html5Token::StartTag {
                    name,
                    self_closing,
                    ..
                } if name == btag && !*self_closing && !is_html5_void_tag(name) => {
                    *depth = depth.saturating_add(1);
                }
                Html5Token::EndTag { name } if name == btag => {
                    if *depth == 0 {
                        self.skip_blocked = None;
                    } else {
                        *depth -= 1;
                    }
                }
                _ => {}
            }
            return true;
        }
        if let Html5Token::StartTag {
            name,
            self_closing,
            ..
        } = tok
        {
            if self.is_blocked_for_mode(name) {
                self.doc.stats.stripped_tags = self.doc.stats.stripped_tags.saturating_add(1);
                if name == "script" {
                    self.cursor.set_state(Html5TokState::ScriptData);
                }
                if !*self_closing && !is_html5_void_tag(name) {
                    self.skip_blocked = Some((name.clone(), 0));
                }
                return true;
            }
        }
        false
    }

    pub(crate) fn process_token(&mut self, tok: Html5Token) -> Option<Html5Token> {
        if self.mode != InsertionMode::Text && self.try_skip_blocked(&tok) {
            return None;
        }
        if self.should_use_foreign_content(&tok) {
            self.step_foreign_content(tok)
        } else {
            self.step_html_mode(tok)
        }
    }

    pub(crate) fn step_html_mode(&mut self, tok: Html5Token) -> Option<Html5Token> {
        match self.mode {
            InsertionMode::Initial => self.step_initial(tok),
            InsertionMode::BeforeHtml => self.step_before_html(tok),
            InsertionMode::BeforeHead => self.step_before_head(tok),
            InsertionMode::InHead => self.step_in_head(tok),
            InsertionMode::InHeadNoscript => self.step_in_head_noscript(tok),
            InsertionMode::AfterHead => self.step_after_head(tok),
            InsertionMode::InBody => self.step_in_body(tok),
            InsertionMode::Text => self.step_text(tok),
            InsertionMode::InTable => self.step_in_table(tok),
            InsertionMode::InTableText => self.step_in_table_text(tok),
            InsertionMode::InCaption => self.step_in_caption(tok),
            InsertionMode::InColumnGroup => self.step_in_colgroup(tok),
            InsertionMode::InTableBody => self.step_in_table_body(tok),
            InsertionMode::InRow => self.step_in_row(tok),
            InsertionMode::InCell => self.step_in_cell(tok),
            InsertionMode::InSelect => self.step_in_select(tok),
            InsertionMode::InSelectInTable => self.step_in_select_in_table(tok),
            InsertionMode::InTemplate => self.step_in_template(tok),
            InsertionMode::AfterBody => self.step_after_body(tok),
            InsertionMode::InFrameset => self.step_in_frameset(tok),
            InsertionMode::AfterFrameset => self.step_after_frameset(tok),
            InsertionMode::AfterAfterBody => self.step_after_after_body(tok),
            InsertionMode::AfterAfterFrameset => self.step_after_after_frameset(tok),
        }
    }

    fn materialize_root_html(&mut self, attrs: &[(String, String)]) {
        let eid = self.doc.create_element("html");
        for (k, v) in attrs {
            let _ = self.doc.set_attr(eid, k, v);
        }
        let _ = self.doc.append_child(self.doc.root, eid);
        self.open_elements.push(eid);
    }

    fn step_initial(&mut self, tok: Html5Token) -> Option<Html5Token> {
        match tok {
            Html5Token::Character(s) => {
                let (_, rest) = split_leading_html_ws(&s);
                if rest.is_empty() {
                    return None;
                }
                self.doc.quirks_mode = true;
                self.mode = InsertionMode::BeforeHtml;
                Some(Html5Token::Character(rest.to_string()))
            }
            Html5Token::Comment(c) => {
                self.insert_comment(&c, true);
                None
            }
            Html5Token::Doctype {
                name,
                public_id,
                system_id,
                force_quirks,
            } => {
                let pos = self.doc.node(self.doc.root).map_or(0, |n| n.children.len());
                self.doc.quirks_mode = is_quirky_doctype(
                    force_quirks,
                    name.as_deref(),
                    public_id.as_deref(),
                    system_id.as_deref(),
                );
                self.doc.doctype = Some((
                    pos,
                    HtmlDoctype {
                        name,
                        public_id,
                        system_id,
                    },
                ));
                self.mode = InsertionMode::BeforeHtml;
                None
            }
            other => {
                self.doc.quirks_mode = true;
                self.mode = InsertionMode::BeforeHtml;
                Some(other)
            }
        }
    }

    fn step_before_html(&mut self, tok: Html5Token) -> Option<Html5Token> {
        match tok {
            Html5Token::Doctype { .. } | Html5Token::ProcessingInstruction(_) => None,
            Html5Token::Comment(c) => {
                self.insert_comment(&c, true);
                None
            }
            Html5Token::Character(s) => {
                let (_, rest) = split_leading_html_ws(&s);
                if rest.is_empty() {
                    return None;
                }
                self.materialize_root_html(&[]);
                self.mode = InsertionMode::BeforeHead;
                Some(Html5Token::Character(rest.to_string()))
            }
            Html5Token::StartTag { ref name, ref attrs, .. } if name == "html" => {
                self.materialize_root_html(attrs);
                self.mode = InsertionMode::BeforeHead;
                None
            }
            Html5Token::EndTag { ref name }
                if !matches!(name.as_str(), "head" | "body" | "html" | "br") =>
            {
                None
            }
            other => {
                self.materialize_root_html(&[]);
                self.mode = InsertionMode::BeforeHead;
                Some(other)
            }
        }
    }

    fn step_before_head(&mut self, tok: Html5Token) -> Option<Html5Token> {
        match tok {
            Html5Token::Character(s) => {
                let (_, rest) = split_leading_html_ws(&s);
                if rest.is_empty() {
                    return None;
                }
                let hid = self.insert_html_elem("head", &[], true);
                self.head_element = Some(hid);
                self.mode = InsertionMode::InHead;
                Some(Html5Token::Character(rest.to_string()))
            }
            Html5Token::Comment(c) => {
                self.insert_comment(&c, false);
                None
            }
            Html5Token::Doctype { .. } | Html5Token::ProcessingInstruction(_) => None,
            Html5Token::StartTag { ref name, .. } if name == "html" => self.step_in_body(tok),
            Html5Token::StartTag {
                ref name,
                ref attrs,
                ..
            } if name == "head" => {
                let hid = self.insert_html_elem("head", attrs, true);
                self.head_element = Some(hid);
                self.mode = InsertionMode::InHead;
                None
            }
            Html5Token::EndTag { ref name }
                if !matches!(name.as_str(), "head" | "body" | "html" | "br") =>
            {
                None
            }
            other => {
                let hid = self.insert_html_elem("head", &[], true);
                self.head_element = Some(hid);
                self.mode = InsertionMode::InHead;
                Some(other)
            }
        }
    }

    pub(crate) fn step_in_head(&mut self, tok: Html5Token) -> Option<Html5Token> {
        match tok {
            Html5Token::Character(s) => {
                let (ws, rest) = split_leading_html_ws(&s);
                if !ws.is_empty() {
                    self.insert_chars(ws);
                }
                if rest.is_empty() {
                    return None;
                }
                let _ = self.open_elements.pop();
                self.mode = InsertionMode::AfterHead;
                Some(Html5Token::Character(rest.to_string()))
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
                "base" | "basefont" | "bgsound" | "link" | "meta" => {
                    let _ = self.insert_html_elem(name, attrs, false);
                    None
                }
                "title" => {
                    let _ = self.insert_html_elem("title", attrs, true);
                    self.switch_raw_text_mode(Html5TokState::Rcdata);
                    None
                }
                "noframes" | "style" => {
                    let _ = self.insert_html_elem(name, attrs, true);
                    self.switch_raw_text_mode(Html5TokState::Rawtext);
                    None
                }
                "noscript" if self.opts.scripting => {
                    let _ = self.insert_html_elem("noscript", attrs, true);
                    self.switch_raw_text_mode(Html5TokState::Rawtext);
                    None
                }
                "noscript" => {
                    let _ = self.insert_html_elem("noscript", attrs, true);
                    self.mode = InsertionMode::InHeadNoscript;
                    None
                }
                "script" => {
                    let _ = self.insert_html_elem("script", attrs, true);
                    self.switch_raw_text_mode(Html5TokState::ScriptData);
                    None
                }
                "template" => {
                    self.try_open_template(attrs, true);
                    None
                }
                "head" => None,
                _ => {
                    let _ = self.open_elements.pop();
                    self.mode = InsertionMode::AfterHead;
                    Some(tok)
                }
            },
            Html5Token::EndTag { ref name } => match name.as_str() {
                "head" => {
                    let _ = self.open_elements.pop();
                    self.mode = InsertionMode::AfterHead;
                    None
                }
                "body" | "html" | "br" => {
                    let _ = self.open_elements.pop();
                    self.mode = InsertionMode::AfterHead;
                    Some(tok)
                }
                "template" => {
                    self.close_template_elem();
                    None
                }
                _ => None,
            },
        }
    }

    fn step_in_head_noscript(&mut self, tok: Html5Token) -> Option<Html5Token> {
        match &tok {
            Html5Token::Doctype { .. } | Html5Token::ProcessingInstruction(_) => None,
            Html5Token::StartTag { name, .. } if name == "html" => self.step_in_body(tok),
            Html5Token::EndTag { name } if name == "noscript" => {
                let _ = self.open_elements.pop();
                self.mode = InsertionMode::InHead;
                None
            }
            Html5Token::Character(s) if is_html_ws_str(s) => self.step_in_head(tok),
            Html5Token::Comment(_) => self.step_in_head(tok),
            Html5Token::StartTag { name, .. }
                if matches!(
                    name.as_str(),
                    "basefont" | "bgsound" | "link" | "meta" | "noframes" | "style"
                ) =>
            {
                self.step_in_head(tok)
            }
            Html5Token::StartTag { name, .. } if matches!(name.as_str(), "head" | "noscript") => {
                None
            }
            Html5Token::EndTag { name } if name != "br" => None,
            _ => {
                let _ = self.open_elements.pop();
                self.mode = InsertionMode::InHead;
                Some(tok)
            }
        }
    }

    fn step_after_head(&mut self, tok: Html5Token) -> Option<Html5Token> {
        match tok {
            Html5Token::Character(s) => {
                let (ws, rest) = split_leading_html_ws(&s);
                if !ws.is_empty() {
                    self.insert_chars(ws);
                }
                if rest.is_empty() {
                    return None;
                }
                let _ = self.insert_html_elem("body", &[], true);
                self.mode = InsertionMode::InBody;
                Some(Html5Token::Character(rest.to_string()))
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
                "body" => {
                    let _ = self.insert_html_elem("body", attrs, true);
                    self.frameset_ok = false;
                    self.mode = InsertionMode::InBody;
                    None
                }
                "frameset" => {
                    let _ = self.insert_html_elem("frameset", attrs, true);
                    self.mode = InsertionMode::InFrameset;
                    None
                }
                t if HEAD_META_TAGS.contains(&t) => {
                    if let Some(hid) = self.head_element {
                        self.open_elements.push(hid);
                        let out = self.step_in_head(tok);
                        self.open_elements.retain(|&id| id != hid);
                        out
                    } else {
                        None
                    }
                }
                "head" => None,
                _ => {
                    let _ = self.insert_html_elem("body", &[], true);
                    self.mode = InsertionMode::InBody;
                    Some(tok)
                }
            },
            Html5Token::EndTag { ref name } => match name.as_str() {
                "template" => self.step_in_head(tok),
                "body" | "html" | "br" => {
                    let _ = self.insert_html_elem("body", &[], true);
                    self.mode = InsertionMode::InBody;
                    Some(tok)
                }
                _ => None,
            },
        }
    }

    fn step_text(&mut self, tok: Html5Token) -> Option<Html5Token> {
        match tok {
            Html5Token::Character(s) => {
                self.insert_chars(&s);
                None
            }
            Html5Token::EndTag { .. } => {
                if let Some(nid) = self.open_elements.pop() {
                    if self.is_html_tag(nid, "script") {
                        self.finalize_script_node(nid);
                    } else if self.is_html_tag(nid, "style") {
                        self.finalize_style_node(nid);
                    }
                }
                self.mode = self.original_mode;
                None
            }
            _ => None,
        }
    }

    pub(crate) fn step_in_body(&mut self, tok: Html5Token) -> Option<Html5Token> {
        match tok {
            Html5Token::Character(mut s) => {
                if self.strip_leading_lf {
                    self.strip_leading_lf = false;
                    if let Some(rest) = s.strip_prefix('\n') {
                        s = rest.to_string();
                    }
                }
                if s.is_empty() {
                    return None;
                }
                self.reconstruct_active_fmt();
                self.insert_chars(&s);
                if !is_html_ws_str(&s) {
                    self.frameset_ok = false;
                }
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
            } => self.step_in_body_start(name, attrs, self_closing),
            Html5Token::EndTag { name } => self.step_in_body_end(&name),
        }
    }

    fn close_list_or_dl_item(&mut self, is_li: bool) {
        self.frameset_ok = false;
        let mut idx = self.open_elements.len();
        while idx > 0 {
            idx -= 1;
            let nid = self.open_elements[idx];
            if self.doc.is_shadow_root(nid) {
                break;
            }
            let ns = self.ns_of(nid);
            let tag = self.tag_of(nid);
            let hit = ns == HtmlNamespace::Html
                && if is_li { tag == "li" } else { tag == "dd" || tag == "dt" };
            if hit {
                let target = tag.to_string();
                self.generate_implied_end_tags(Some(&target), false);
                self.pop_until_html(&target);
                break;
            }
            if is_special_tag(ns, tag)
                && !(ns == HtmlNamespace::Html && matches!(tag, "address" | "div" | "p"))
            {
                break;
            }
        }
        if self.in_button_scope("p") {
            self.close_p_element();
        }
    }

    fn step_in_body_start(
        &mut self,
        name: String,
        attrs: Vec<(String, String)>,
        self_closing: bool,
    ) -> Option<Html5Token> {
        let _ = self.strip_leading_lf;
        self.strip_leading_lf = false;
        match name.as_str() {
            "html" => {
                if !self.in_template_on_stack() {
                    if let Some(&root_html) = self.open_elements.first() {
                        self.merge_attrs_if_absent(root_html, &attrs);
                    }
                }
                None
            }
            t if HEAD_META_TAGS.contains(&t) => {
                if t == "template" {
                    self.try_open_template(&attrs, false);
                    None
                } else {
                    self.step_in_head(Html5Token::StartTag {
                        name,
                        attrs,
                        self_closing,
                    })
                }
            }
            "body" => {
                if self.open_elements.len() >= 2
                    && self.is_html_tag(self.open_elements[1], "body")
                    && !self.in_template_on_stack()
                {
                    self.frameset_ok = false;
                    self.merge_attrs_if_absent(self.open_elements[1], &attrs);
                }
                None
            }
            "frameset" => {
                if self.open_elements.len() >= 2
                    && self.is_html_tag(self.open_elements[1], "body")
                    && self.frameset_ok
                {
                    let body_id = self.open_elements[1];
                    if let Some(pid) = self.doc.node(body_id).and_then(|n| n.parent) {
                        let _ = self.doc.remove_child(pid, body_id);
                    }
                    self.open_elements.truncate(1);
                    let _ = self.insert_html_elem("frameset", &attrs, true);
                    self.mode = InsertionMode::InFrameset;
                }
                None
            }
            t if BLOCK_OPEN_CLOSE_P.contains(&t) => {
                if self.in_button_scope("p") {
                    self.close_p_element();
                }
                let _ = self.insert_html_elem(t, &attrs, true);
                None
            }
            "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
                if self.in_button_scope("p") {
                    self.close_p_element();
                }
                if self.current_node().is_some_and(|n| {
                    self.ns_of(n) == HtmlNamespace::Html
                        && matches!(self.tag_of(n), "h1" | "h2" | "h3" | "h4" | "h5" | "h6")
                }) {
                    let _ = self.open_elements.pop();
                }
                let _ = self.insert_html_elem(&name, &attrs, true);
                None
            }
            "pre" | "listing" => {
                if self.in_button_scope("p") {
                    self.close_p_element();
                }
                let _ = self.insert_html_elem(&name, &attrs, true);
                self.strip_leading_lf = true;
                self.frameset_ok = false;
                None
            }
            "form" => {
                let in_tpl = self.in_template_on_stack();
                if self.form_element.is_none() || in_tpl {
                    if self.in_button_scope("p") {
                        self.close_p_element();
                    }
                    let fid = self.insert_html_elem("form", &attrs, true);
                    if !in_tpl {
                        self.form_element = Some(fid);
                    }
                }
                None
            }
            "li" => {
                self.close_list_or_dl_item(true);
                let _ = self.insert_html_elem("li", &attrs, true);
                None
            }
            "dd" | "dt" => {
                self.close_list_or_dl_item(false);
                let _ = self.insert_html_elem(&name, &attrs, true);
                None
            }
            "plaintext" => {
                if self.in_button_scope("p") {
                    self.close_p_element();
                }
                let _ = self.insert_html_elem("plaintext", &attrs, true);
                self.cursor.set_state(Html5TokState::Plaintext);
                None
            }
            "button" => {
                if self.in_scope("button") {
                    self.generate_implied_end_tags(None, false);
                    self.pop_until_html("button");
                }
                self.reconstruct_active_fmt();
                let _ = self.insert_html_elem("button", &attrs, true);
                self.frameset_ok = false;
                None
            }
            "a" => {
                if let Some(aid) = self.has_active_fmt_tag("a") {
                    let _ = self.run_adoption_agency("a");
                    self.remove_from_active_fmt_and_stack(aid);
                }
                self.reconstruct_active_fmt();
                let nid = self.insert_html_elem("a", &attrs, true);
                self.push_active_fmt(nid, "a", attrs);
                None
            }
            "nobr" => {
                self.reconstruct_active_fmt();
                if self.in_scope("nobr") {
                    let _ = self.run_adoption_agency("nobr");
                    self.reconstruct_active_fmt();
                }
                let nid = self.insert_html_elem("nobr", &attrs, true);
                self.push_active_fmt(nid, "nobr", attrs);
                None
            }
            t if is_formatting_tag(t) => {
                self.reconstruct_active_fmt();
                let nid = self.insert_html_elem(t, &attrs, true);
                self.push_active_fmt(nid, t, attrs);
                None
            }
            "applet" | "marquee" | "object" => {
                self.reconstruct_active_fmt();
                let _ = self.insert_html_elem(&name, &attrs, true);
                self.active_fmt.push(ActiveFmtEntry::Marker);
                self.frameset_ok = false;
                None
            }
            "table" => {
                if !self.doc.quirks_mode && self.in_button_scope("p") {
                    self.close_p_element();
                }
                let _ = self.insert_html_elem("table", &attrs, true);
                self.frameset_ok = false;
                self.mode = InsertionMode::InTable;
                None
            }
            "area" | "br" | "embed" | "img" | "keygen" | "wbr" => {
                self.reconstruct_active_fmt();
                let _ = self.insert_html_elem(&name, &attrs, false);
                self.frameset_ok = false;
                None
            }
            "input" => {
                self.reconstruct_active_fmt();
                let _ = self.insert_html_elem("input", &attrs, false);
                if !attrs
                    .iter()
                    .any(|(k, v)| k == "type" && v.eq_ignore_ascii_case("hidden"))
                {
                    self.frameset_ok = false;
                }
                None
            }
            "param" | "source" | "track" => {
                let _ = self.insert_html_elem(&name, &attrs, false);
                None
            }
            "hr" => {
                if self.in_button_scope("p") {
                    self.close_p_element();
                }
                let _ = self.insert_html_elem("hr", &attrs, false);
                self.frameset_ok = false;
                None
            }
            "image" => Some(Html5Token::StartTag {
                name: "img".to_string(),
                attrs,
                self_closing,
            }),
            "textarea" => {
                let _ = self.insert_html_elem("textarea", &attrs, true);
                self.strip_leading_lf = true;
                self.frameset_ok = false;
                self.switch_raw_text_mode(Html5TokState::Rcdata);
                None
            }
            "xmp" => {
                if self.in_button_scope("p") {
                    self.close_p_element();
                }
                self.reconstruct_active_fmt();
                self.frameset_ok = false;
                let _ = self.insert_html_elem("xmp", &attrs, true);
                self.switch_raw_text_mode(Html5TokState::Rawtext);
                None
            }
            "iframe" => {
                self.frameset_ok = false;
                let _ = self.insert_html_elem("iframe", &attrs, true);
                self.switch_raw_text_mode(Html5TokState::Rawtext);
                None
            }
            "noembed" => {
                let _ = self.insert_html_elem("noembed", &attrs, true);
                self.switch_raw_text_mode(Html5TokState::Rawtext);
                None
            }
            "noscript" if self.opts.scripting => {
                let _ = self.insert_html_elem("noscript", &attrs, true);
                self.switch_raw_text_mode(Html5TokState::Rawtext);
                None
            }
            "select" => {
                self.reconstruct_active_fmt();
                let _ = self.insert_html_elem("select", &attrs, true);
                self.frameset_ok = false;
                self.mode = if matches!(
                    self.mode,
                    InsertionMode::InTable
                        | InsertionMode::InCaption
                        | InsertionMode::InTableBody
                        | InsertionMode::InRow
                        | InsertionMode::InCell
                ) {
                    InsertionMode::InSelectInTable
                } else {
                    InsertionMode::InSelect
                };
                None
            }
            "optgroup" | "option" => {
                if self.current_node().is_some_and(|n| self.is_html_tag(n, "option")) {
                    let _ = self.open_elements.pop();
                }
                self.reconstruct_active_fmt();
                let _ = self.insert_html_elem(&name, &attrs, true);
                None
            }
            "rb" | "rtc" => {
                if self.in_scope("ruby") {
                    self.generate_implied_end_tags(None, false);
                }
                let _ = self.insert_html_elem(&name, &attrs, true);
                None
            }
            "rp" | "rt" => {
                if self.in_scope("ruby") {
                    self.generate_implied_end_tags(Some("rtc"), false);
                }
                let _ = self.insert_html_elem(&name, &attrs, true);
                None
            }
            "math" => {
                self.reconstruct_active_fmt();
                let _ = self.create_and_insert_elem(
                    "math",
                    HtmlNamespace::MathMl,
                    &attrs,
                    !self_closing,
                );
                None
            }
            "svg" => {
                self.reconstruct_active_fmt();
                let _ = self.create_and_insert_elem(
                    "svg",
                    HtmlNamespace::Svg,
                    &attrs,
                    !self_closing,
                );
                None
            }
            t if TABLE_ORPHAN_TAGS.contains(&t) => None,
            _ => {
                self.reconstruct_active_fmt();
                let _ = self.insert_html_elem(&name, &attrs, true);
                None
            }
        }
    }

    fn step_in_body_end(&mut self, name: &str) -> Option<Html5Token> {
        match name {
            "template" => self.step_in_head(Html5Token::EndTag {
                name: name.to_string(),
            }),
            "body" => {
                if self.in_scope("body") {
                    self.mode = InsertionMode::AfterBody;
                }
                None
            }
            "html" => {
                if self.in_scope("body") {
                    self.mode = InsertionMode::AfterBody;
                    Some(Html5Token::EndTag {
                        name: name.to_string(),
                    })
                } else {
                    None
                }
            }
            t if BLOCK_END_TAGS.contains(&t) => {
                if self.in_scope(t) {
                    self.generate_implied_end_tags(None, false);
                    self.pop_until_html(t);
                }
                None
            }
            "form" => {
                if !self.in_template_on_stack() {
                    let form_id = self.form_element.take();
                    if let Some(fid) = form_id {
                        if self.in_scope("form") {
                            self.generate_implied_end_tags(None, false);
                            self.open_elements.retain(|&id| id != fid);
                        }
                    }
                } else if self.in_scope("form") {
                    self.generate_implied_end_tags(None, false);
                    self.pop_until_html("form");
                }
                None
            }
            "p" => {
                if !self.in_button_scope("p") {
                    let _ = self.insert_html_elem("p", &[], true);
                }
                self.close_p_element();
                None
            }
            "li" => {
                if self.in_list_item_scope("li") {
                    self.generate_implied_end_tags(Some("li"), false);
                    self.pop_until_html("li");
                }
                None
            }
            "dd" | "dt" => {
                if self.in_scope(name) {
                    self.generate_implied_end_tags(Some(name), false);
                    self.pop_until_html(name);
                }
                None
            }
            "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
                if self.in_scope_any(&["h1", "h2", "h3", "h4", "h5", "h6"]) {
                    self.generate_implied_end_tags(None, false);
                    self.pop_until_html_any(&["h1", "h2", "h3", "h4", "h5", "h6"]);
                }
                None
            }
            t if is_formatting_tag(t) => {
                let _ = self.run_adoption_agency(t);
                None
            }
            "applet" | "marquee" | "object" => {
                if self.in_scope(name) {
                    self.generate_implied_end_tags(None, false);
                    self.pop_until_html(name);
                    self.clear_active_fmt_to_marker();
                }
                None
            }
            "br" => {
                self.reconstruct_active_fmt();
                let _ = self.insert_html_elem("br", &[], false);
                self.frameset_ok = false;
                None
            }
            _ => {
                let mut pos = self.open_elements.len();
                while pos > 0 {
                    pos -= 1;
                    let nid = self.open_elements[pos];
                    if self.is_html_tag(nid, name) {
                        self.generate_implied_end_tags(Some(name), false);
                        self.open_elements.truncate(pos);
                        break;
                    }
                    if is_special_tag(self.ns_of(nid), self.tag_of(nid)) {
                        break;
                    }
                }
                None
            }
        }
    }
}
