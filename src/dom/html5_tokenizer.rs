//! WHATWG HTML5 Section 13.2.5 tokenizer state machine.

use super::html5_tok_decl::{
    decode_amp_or_push, emit_comment, is_html_ws, preprocess_input, push_char_tok,
    push_one_char_tok, step_comment_state, step_doctype_state, DoctypeBuf, TokState,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Html5TokState {
    Data,
    Rcdata,
    Rawtext,
    ScriptData,
    Plaintext,
    CdataSection,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Html5Token {
    Doctype {
        name: Option<String>,
        public_id: Option<String>,
        system_id: Option<String>,
        force_quirks: bool,
    },
    StartTag {
        name: String,
        attrs: Vec<(String, String)>,
        self_closing: bool,
    },
    EndTag {
        name: String,
    },
    Comment(String),
    Character(String),
    ProcessingInstruction(String),
}

struct TagBuf {
    is_end: bool,
    name: String,
    attrs: Vec<(String, String)>,
    cur_attr_name: String,
    cur_attr_val: String,
    has_cur_attr: bool,
    self_closing: bool,
}

impl TagBuf {
    fn new(is_end: bool, first_ch: char) -> Self {
        let mut name = String::new();
        name.push(first_ch.to_ascii_lowercase());
        Self {
            is_end,
            name,
            attrs: Vec::new(),
            cur_attr_name: String::new(),
            cur_attr_val: String::new(),
            has_cur_attr: false,
            self_closing: false,
        }
    }

    fn flush_attr(&mut self) {
        if !self.has_cur_attr {
            return;
        }
        self.has_cur_attr = false;
        let k = std::mem::take(&mut self.cur_attr_name);
        let v = std::mem::take(&mut self.cur_attr_val);
        if !k.is_empty() && !self.attrs.iter().any(|(ek, _)| ek == &k) {
            self.attrs.push((k, v));
        }
    }

    fn start_attr(&mut self, ch: char) {
        self.flush_attr();
        self.has_cur_attr = true;
        self.cur_attr_name.push(ch);
    }

    fn into_token(mut self) -> Html5Token {
        self.flush_attr();
        if self.is_end {
            Html5Token::EndTag { name: self.name }
        } else {
            Html5Token::StartTag {
                name: self.name,
                attrs: self.attrs,
                self_closing: self.self_closing,
            }
        }
    }
}

pub fn tokenize_html5(input: &str) -> Vec<Html5Token> {
    tokenize_html5_with_state(input, Html5TokState::Data, None, false)
}

pub fn tokenize_html5_with_state(
    raw_input: &str,
    initial_state: Html5TokState,
    last_start_tag: Option<&str>,
    xml_violation: bool,
) -> Vec<Html5Token> {
    let mut cursor = Html5TokCursor::new(raw_input, initial_state, last_start_tag, xml_violation);
    let mut out = Vec::new();
    while let Some(tok) = cursor.next_token() {
        match (out.last_mut(), tok) {
            (Some(Html5Token::Character(prev)), Html5Token::Character(next)) => {
                prev.push_str(&next);
            }
            (_, tok) => out.push(tok),
        }
    }
    out
}

pub(crate) struct Html5TokCursor {
    src: String,
    toks: Vec<Html5Token>,
    head: usize,
    state: TokState,
    allow_cdata: bool,
    xml_violation: bool,
    last_start: String,
    tag: Option<TagBuf>,
    dt: Option<DoctypeBuf>,
    comment_buf: String,
    temp_buf: String,
    i: usize,
    eof_flushed: bool,
}

impl Html5TokCursor {
    pub(crate) fn new(
        raw_input: &str,
        initial_state: Html5TokState,
        last_start_tag: Option<&str>,
        xml_violation: bool,
    ) -> Self {
        Self {
            src: preprocess_input(raw_input, xml_violation),
            toks: Vec::new(),
            head: 0,
            state: TokState::from(initial_state),
            allow_cdata: initial_state == Html5TokState::CdataSection,
            xml_violation,
            last_start: last_start_tag.unwrap_or("").to_ascii_lowercase(),
            tag: None,
            dt: None,
            comment_buf: String::new(),
            temp_buf: String::new(),
            i: 0,
            eof_flushed: false,
        }
    }

    pub(crate) fn set_state(&mut self, next: Html5TokState) {
        self.state = TokState::from(next);
    }

    pub(crate) fn set_allow_cdata(&mut self, allow: bool) {
        self.allow_cdata = allow;
    }

    fn pop_buffered(&mut self) -> Option<Html5Token> {
        if self.head >= self.toks.len() {
            return None;
        }
        let tok = std::mem::replace(
            &mut self.toks[self.head],
            Html5Token::Character(String::new()),
        );
        self.head += 1;
        if self.head == self.toks.len() {
            self.toks.clear();
            self.head = 0;
        }
        if let Html5Token::StartTag { ref name, .. } = tok {
            self.last_start.clone_from(name);
        }
        Some(tok)
    }

    pub(crate) fn next_token(&mut self) -> Option<Html5Token> {
        if let Some(tok) = self.pop_buffered() {
            return Some(tok);
        }
        if self.eof_flushed {
            return None;
        }
        self.step_until_token();
        if self.i >= self.src.len() && self.toks.is_empty() && !self.eof_flushed {
            self.eof_flushed = true;
            flush_eof(
                self.state,
                &mut self.tag,
                &mut self.dt,
                &mut self.comment_buf,
                &self.temp_buf,
                &mut self.toks,
                self.xml_violation,
            );
        }
        self.pop_buffered()
    }

    fn step_until_token(&mut self) {
        let mut toks = std::mem::take(&mut self.toks);
        let allow_cdata = self.allow_cdata;
        let xml_violation = self.xml_violation;
        let mut tag = self.tag.take();
        let mut dt = self.dt.take();
        let mut comment_buf = std::mem::take(&mut self.comment_buf);
        let mut temp_buf = std::mem::take(&mut self.temp_buf);
        let mut state = self.state;
        let mut i = self.i;

        while i < self.src.len() {
            let src = &self.src;
            let last_start = &self.last_start;
            let rest = &src[i..];
            let ch = rest.chars().next().expect("non-empty rest");
            let adv = ch.len_utf8();

            match state {
            TokState::Data => match ch {
                '&' => i = decode_amp_or_push(&src, i, false, None, &mut toks),
                '<' => {
                    state = TokState::TagOpen;
                    i += adv;
                }
                _ => {
                    push_one_char_tok(&mut toks, ch);
                    i += adv;
                }
            },
            TokState::Rcdata => match ch {
                '&' => i = decode_amp_or_push(&src, i, false, None, &mut toks),
                '<' => {
                    state = TokState::RcdataLessThan;
                    i += adv;
                }
                '\0' => {
                    push_one_char_tok(&mut toks, '\u{FFFD}');
                    i += adv;
                }
                _ => {
                    push_one_char_tok(&mut toks, ch);
                    i += adv;
                }
            },
            TokState::Rawtext => match ch {
                '<' => {
                    state = TokState::RawtextLessThan;
                    i += adv;
                }
                '\0' => {
                    push_one_char_tok(&mut toks, '\u{FFFD}');
                    i += adv;
                }
                _ => {
                    push_one_char_tok(&mut toks, ch);
                    i += adv;
                }
            },
            TokState::ScriptData => match ch {
                '<' => {
                    state = TokState::ScriptLessThan;
                    i += adv;
                }
                '\0' => {
                    push_one_char_tok(&mut toks, '\u{FFFD}');
                    i += adv;
                }
                _ => {
                    push_one_char_tok(&mut toks, ch);
                    i += adv;
                }
            },
            TokState::Plaintext => {
                push_one_char_tok(&mut toks, if ch == '\0' { '\u{FFFD}' } else { ch });
                i += adv;
            }
            TokState::CdataSection => {
                if ch == ']' {
                    state = TokState::CdataBracket;
                } else {
                    push_one_char_tok(&mut toks, ch);
                }
                i += adv;
            }
            TokState::CdataBracket => {
                if ch == ']' {
                    state = TokState::CdataEnd;
                    i += adv;
                } else {
                    push_one_char_tok(&mut toks, ']');
                    state = TokState::CdataSection;
                }
            }
            TokState::CdataEnd => {
                if ch == ']' {
                    push_one_char_tok(&mut toks, ']');
                    i += adv;
                } else if ch == '>' {
                    state = TokState::Data;
                    i += adv;
                } else {
                    push_char_tok(&mut toks, "]]");
                    state = TokState::CdataSection;
                }
            }
            TokState::TagOpen => match ch {
                '!' => {
                    state = TokState::MarkupDeclOpen;
                    i += adv;
                }
                '/' => {
                    state = TokState::EndTagOpen;
                    i += adv;
                }
                c if c.is_ascii_alphabetic() => {
                    tag = Some(TagBuf::new(false, c));
                    state = TokState::TagName;
                    i += adv;
                }
                '?' => {
                    comment_buf.clear();
                    state = TokState::BogusComment;
                }
                _ => {
                    push_one_char_tok(&mut toks, '<');
                    state = TokState::Data;
                }
            },
            TokState::EndTagOpen => match ch {
                c if c.is_ascii_alphabetic() => {
                    tag = Some(TagBuf::new(true, c));
                    state = TokState::TagName;
                    i += adv;
                }
                '>' => {
                    state = TokState::Data;
                    i += adv;
                }
                _ => {
                    comment_buf.clear();
                    state = TokState::BogusComment;
                }
            },
            TokState::TagName => {
                if is_html_ws(ch) {
                    state = TokState::BeforeAttrName;
                } else if ch == '/' {
                    state = TokState::SelfClosingStartTag;
                } else if ch == '>' {
                    if let Some(t) = tag.take() {
                        toks.push(t.into_token());
                    }
                    state = TokState::Data;
                } else {
                    let out_c = if ch == '\0' {
                        '\u{FFFD}'
                    } else {
                        ch.to_ascii_lowercase()
                    };
                    if let Some(t) = tag.as_mut() {
                        t.name.push(out_c);
                    }
                }
                i += adv;
            }
            TokState::RcdataLessThan => {
                if ch == '/' {
                    temp_buf.clear();
                    state = TokState::RcdataEndTagOpen;
                    i += adv;
                } else {
                    push_one_char_tok(&mut toks, '<');
                    state = TokState::Rcdata;
                }
            }
            TokState::RawtextLessThan => {
                if ch == '/' {
                    temp_buf.clear();
                    state = TokState::RawtextEndTagOpen;
                    i += adv;
                } else {
                    push_one_char_tok(&mut toks, '<');
                    state = TokState::Rawtext;
                }
            }
            TokState::RcdataEndTagOpen => {
                if ch.is_ascii_alphabetic() {
                    tag = Some(TagBuf::new(true, ch));
                    temp_buf.push(ch);
                    state = TokState::RcdataEndTagName;
                    i += adv;
                } else {
                    push_char_tok(&mut toks, "</");
                    state = TokState::Rcdata;
                }
            }
            TokState::RawtextEndTagOpen => {
                if ch.is_ascii_alphabetic() {
                    tag = Some(TagBuf::new(true, ch));
                    temp_buf.push(ch);
                    state = TokState::RawtextEndTagName;
                    i += adv;
                } else {
                    push_char_tok(&mut toks, "</");
                    state = TokState::Rawtext;
                }
            }
            TokState::RcdataEndTagName => {
                let (next, consume) = step_end_tag_name(
                    ch,
                    TokState::Rcdata,
                    TokState::RcdataEndTagName,
                    &last_start,
                    &mut tag,
                    &mut temp_buf,
                    &mut toks,
                );
                state = next;
                if consume {
                    i += adv;
                }
            }
            TokState::RawtextEndTagName => {
                let (next, consume) = step_end_tag_name(
                    ch,
                    TokState::Rawtext,
                    TokState::RawtextEndTagName,
                    &last_start,
                    &mut tag,
                    &mut temp_buf,
                    &mut toks,
                );
                state = next;
                if consume {
                    i += adv;
                }
            }
            TokState::ScriptLessThan => match ch {
                '/' => {
                    temp_buf.clear();
                    state = TokState::ScriptEndTagOpen;
                    i += adv;
                }
                '!' => {
                    push_char_tok(&mut toks, "<!");
                    state = TokState::ScriptEscapeStart;
                    i += adv;
                }
                _ => {
                    push_one_char_tok(&mut toks, '<');
                    state = TokState::ScriptData;
                }
            },
            TokState::ScriptEndTagOpen => {
                if ch.is_ascii_alphabetic() {
                    tag = Some(TagBuf::new(true, ch));
                    temp_buf.push(ch);
                    state = TokState::ScriptEndTagName;
                    i += adv;
                } else {
                    push_char_tok(&mut toks, "</");
                    state = TokState::ScriptData;
                }
            }
            TokState::ScriptEndTagName => {
                let (next, consume) = step_end_tag_name(
                    ch,
                    TokState::ScriptData,
                    TokState::ScriptEndTagName,
                    &last_start,
                    &mut tag,
                    &mut temp_buf,
                    &mut toks,
                );
                state = next;
                if consume {
                    i += adv;
                }
            }
            TokState::ScriptEscapeStart => {
                if ch == '-' {
                    push_one_char_tok(&mut toks, '-');
                    state = TokState::ScriptEscapeStartDash;
                    i += adv;
                } else {
                    state = TokState::ScriptData;
                }
            }
            TokState::ScriptEscapeStartDash => {
                if ch == '-' {
                    push_one_char_tok(&mut toks, '-');
                    state = TokState::ScriptEscapedDashDash;
                    i += adv;
                } else {
                    state = TokState::ScriptData;
                }
            }
            TokState::ScriptEscaped => match ch {
                '-' => {
                    push_one_char_tok(&mut toks, '-');
                    state = TokState::ScriptEscapedDash;
                    i += adv;
                }
                '<' => {
                    state = TokState::ScriptEscapedLessThan;
                    i += adv;
                }
                '\0' => {
                    push_one_char_tok(&mut toks, '\u{FFFD}');
                    i += adv;
                }
                _ => {
                    push_one_char_tok(&mut toks, ch);
                    i += adv;
                }
            },
            TokState::ScriptEscapedDash => match ch {
                '-' => {
                    push_one_char_tok(&mut toks, '-');
                    state = TokState::ScriptEscapedDashDash;
                    i += adv;
                }
                '<' => {
                    state = TokState::ScriptEscapedLessThan;
                    i += adv;
                }
                '\0' => {
                    push_one_char_tok(&mut toks, '\u{FFFD}');
                    state = TokState::ScriptEscaped;
                    i += adv;
                }
                _ => {
                    push_one_char_tok(&mut toks, ch);
                    state = TokState::ScriptEscaped;
                    i += adv;
                }
            },
            TokState::ScriptEscapedDashDash => match ch {
                '-' => {
                    push_one_char_tok(&mut toks, '-');
                    i += adv;
                }
                '<' => {
                    state = TokState::ScriptEscapedLessThan;
                    i += adv;
                }
                '>' => {
                    push_one_char_tok(&mut toks, '>');
                    state = TokState::ScriptData;
                    i += adv;
                }
                '\0' => {
                    push_one_char_tok(&mut toks, '\u{FFFD}');
                    state = TokState::ScriptEscaped;
                    i += adv;
                }
                _ => {
                    push_one_char_tok(&mut toks, ch);
                    state = TokState::ScriptEscaped;
                    i += adv;
                }
            },
            TokState::ScriptEscapedLessThan => {
                if ch == '/' {
                    temp_buf.clear();
                    state = TokState::ScriptEscapedEndTagOpen;
                    i += adv;
                } else if ch.is_ascii_alphabetic() {
                    temp_buf.clear();
                    push_one_char_tok(&mut toks, '<');
                    state = TokState::ScriptDoubleEscapeStart;
                } else {
                    push_one_char_tok(&mut toks, '<');
                    state = TokState::ScriptEscaped;
                }
            }
            TokState::ScriptEscapedEndTagOpen => {
                if ch.is_ascii_alphabetic() {
                    tag = Some(TagBuf::new(true, ch));
                    temp_buf.push(ch);
                    state = TokState::ScriptEscapedEndTagName;
                    i += adv;
                } else {
                    push_char_tok(&mut toks, "</");
                    state = TokState::ScriptEscaped;
                }
            }
            TokState::ScriptEscapedEndTagName => {
                let (next, consume) = step_end_tag_name(
                    ch,
                    TokState::ScriptEscaped,
                    TokState::ScriptEscapedEndTagName,
                    &last_start,
                    &mut tag,
                    &mut temp_buf,
                    &mut toks,
                );
                state = next;
                if consume {
                    i += adv;
                }
            }
            TokState::ScriptDoubleEscapeStart => {
                if is_html_ws(ch) || ch == '/' || ch == '>' {
                    push_one_char_tok(&mut toks, ch);
                    state = if temp_buf.eq_ignore_ascii_case("script") {
                        TokState::ScriptDoubleEscaped
                    } else {
                        TokState::ScriptEscaped
                    };
                    i += adv;
                } else if ch.is_ascii_alphabetic() {
                    temp_buf.push(ch.to_ascii_lowercase());
                    push_one_char_tok(&mut toks, ch);
                    i += adv;
                } else {
                    state = TokState::ScriptEscaped;
                }
            }
            TokState::ScriptDoubleEscaped => match ch {
                '-' => {
                    push_one_char_tok(&mut toks, '-');
                    state = TokState::ScriptDoubleEscapedDash;
                    i += adv;
                }
                '<' => {
                    push_one_char_tok(&mut toks, '<');
                    state = TokState::ScriptDoubleEscapedLessThan;
                    i += adv;
                }
                '\0' => {
                    push_one_char_tok(&mut toks, '\u{FFFD}');
                    i += adv;
                }
                _ => {
                    push_one_char_tok(&mut toks, ch);
                    i += adv;
                }
            },
            TokState::ScriptDoubleEscapedDash => match ch {
                '-' => {
                    push_one_char_tok(&mut toks, '-');
                    state = TokState::ScriptDoubleEscapedDashDash;
                    i += adv;
                }
                '<' => {
                    push_one_char_tok(&mut toks, '<');
                    state = TokState::ScriptDoubleEscapedLessThan;
                    i += adv;
                }
                '\0' => {
                    push_one_char_tok(&mut toks, '\u{FFFD}');
                    state = TokState::ScriptDoubleEscaped;
                    i += adv;
                }
                _ => {
                    push_one_char_tok(&mut toks, ch);
                    state = TokState::ScriptDoubleEscaped;
                    i += adv;
                }
            },
            TokState::ScriptDoubleEscapedDashDash => match ch {
                '-' => {
                    push_one_char_tok(&mut toks, '-');
                    i += adv;
                }
                '<' => {
                    push_one_char_tok(&mut toks, '<');
                    state = TokState::ScriptDoubleEscapedLessThan;
                    i += adv;
                }
                '>' => {
                    push_one_char_tok(&mut toks, '>');
                    state = TokState::ScriptData;
                    i += adv;
                }
                '\0' => {
                    push_one_char_tok(&mut toks, '\u{FFFD}');
                    state = TokState::ScriptDoubleEscaped;
                    i += adv;
                }
                _ => {
                    push_one_char_tok(&mut toks, ch);
                    state = TokState::ScriptDoubleEscaped;
                    i += adv;
                }
            },
            TokState::ScriptDoubleEscapedLessThan => {
                if ch == '/' {
                    temp_buf.clear();
                    push_one_char_tok(&mut toks, '/');
                    state = TokState::ScriptDoubleEscapeEnd;
                    i += adv;
                } else {
                    state = TokState::ScriptDoubleEscaped;
                }
            }
            TokState::ScriptDoubleEscapeEnd => {
                if is_html_ws(ch) || ch == '/' || ch == '>' {
                    push_one_char_tok(&mut toks, ch);
                    state = if temp_buf.eq_ignore_ascii_case("script") {
                        TokState::ScriptEscaped
                    } else {
                        TokState::ScriptDoubleEscaped
                    };
                    i += adv;
                } else if ch.is_ascii_alphabetic() {
                    temp_buf.push(ch.to_ascii_lowercase());
                    push_one_char_tok(&mut toks, ch);
                    i += adv;
                } else {
                    state = TokState::ScriptDoubleEscaped;
                }
            }
            TokState::BeforeAttrName => {
                if is_html_ws(ch) {
                    i += adv;
                } else if ch == '/' || ch == '>' {
                    state = TokState::AfterAttrName;
                } else if ch == '=' {
                    if let Some(t) = tag.as_mut() {
                        t.start_attr('=');
                    }
                    state = TokState::AttrName;
                    i += adv;
                } else {
                    if let Some(t) = tag.as_mut() {
                        t.flush_attr();
                        t.has_cur_attr = true;
                    }
                    state = TokState::AttrName;
                }
            }
            TokState::AttrName => {
                if is_html_ws(ch) || ch == '/' || ch == '>' {
                    state = TokState::AfterAttrName;
                } else if ch == '=' {
                    state = TokState::BeforeAttrVal;
                    i += adv;
                } else {
                    let out_c = if ch == '\0' {
                        '\u{FFFD}'
                    } else {
                        ch.to_ascii_lowercase()
                    };
                    if let Some(t) = tag.as_mut() {
                        t.cur_attr_name.push(out_c);
                    }
                    i += adv;
                }
            }
            TokState::AfterAttrName => {
                if is_html_ws(ch) {
                    i += adv;
                } else if ch == '/' {
                    state = TokState::SelfClosingStartTag;
                    i += adv;
                } else if ch == '=' {
                    state = TokState::BeforeAttrVal;
                    i += adv;
                } else if ch == '>' {
                    if let Some(t) = tag.take() {
                        toks.push(t.into_token());
                    }
                    state = TokState::Data;
                    i += adv;
                } else {
                    if let Some(t) = tag.as_mut() {
                        t.start_attr(ch.to_ascii_lowercase());
                    }
                    state = TokState::AttrName;
                    i += adv;
                }
            }
            TokState::BeforeAttrVal => {
                if is_html_ws(ch) {
                    i += adv;
                } else if ch == '"' {
                    state = TokState::AttrValDouble;
                    i += adv;
                } else if ch == '\'' {
                    state = TokState::AttrValSingle;
                    i += adv;
                } else if ch == '>' {
                    if let Some(t) = tag.take() {
                        toks.push(t.into_token());
                    }
                    state = TokState::Data;
                    i += adv;
                } else {
                    state = TokState::AttrValUnquoted;
                }
            }
            TokState::AttrValDouble | TokState::AttrValSingle => {
                let q = if matches!(state, TokState::AttrValDouble) {
                    '"'
                } else {
                    '\''
                };
                if ch == q {
                    state = TokState::AfterAttrValQuoted;
                    i += adv;
                } else if ch == '&' {
                    let buf = tag.as_mut().map(|t| &mut t.cur_attr_val);
                    i = decode_amp_or_push(&src, i, true, buf, &mut toks);
                } else {
                    let out_c = if ch == '\0' { '\u{FFFD}' } else { ch };
                    if let Some(t) = tag.as_mut() {
                        t.cur_attr_val.push(out_c);
                    }
                    i += adv;
                }
            }
            TokState::AttrValUnquoted => {
                if is_html_ws(ch) {
                    state = TokState::BeforeAttrName;
                    i += adv;
                } else if ch == '&' {
                    let buf = tag.as_mut().map(|t| &mut t.cur_attr_val);
                    i = decode_amp_or_push(&src, i, true, buf, &mut toks);
                } else if ch == '>' {
                    if let Some(t) = tag.take() {
                        toks.push(t.into_token());
                    }
                    state = TokState::Data;
                    i += adv;
                } else {
                    let out_c = if ch == '\0' { '\u{FFFD}' } else { ch };
                    if let Some(t) = tag.as_mut() {
                        t.cur_attr_val.push(out_c);
                    }
                    i += adv;
                }
            }
            TokState::AfterAttrValQuoted => {
                if is_html_ws(ch) {
                    state = TokState::BeforeAttrName;
                    i += adv;
                } else if ch == '/' {
                    state = TokState::SelfClosingStartTag;
                    i += adv;
                } else if ch == '>' {
                    if let Some(t) = tag.take() {
                        toks.push(t.into_token());
                    }
                    state = TokState::Data;
                    i += adv;
                } else {
                    state = TokState::BeforeAttrName;
                }
            }
            TokState::SelfClosingStartTag => {
                if ch == '>' {
                    if let Some(mut t) = tag.take() {
                        t.self_closing = true;
                        toks.push(t.into_token());
                    }
                    state = TokState::Data;
                    i += adv;
                } else {
                    state = TokState::BeforeAttrName;
                }
            }
            TokState::MarkupDeclOpen => {
                if rest.starts_with("--") {
                    comment_buf.clear();
                    state = TokState::CommentStart;
                    i += 2;
                } else if rest.get(..7).is_some_and(|s| s.eq_ignore_ascii_case("doctype")) {
                    state = TokState::Doctype;
                    i += 7;
                } else if allow_cdata && rest.starts_with("[CDATA[") {
                    state = TokState::CdataSection;
                    i += 7;
                } else {
                    comment_buf.clear();
                    state = TokState::BogusComment;
                }
            }
            TokState::BogusComment
            | TokState::CommentStart
            | TokState::CommentStartDash
            | TokState::Comment
            | TokState::CommentLessThan
            | TokState::CommentLessThanBang
            | TokState::CommentLessThanBangDash
            | TokState::CommentLessThanBangDashDash
            | TokState::CommentEndDash
            | TokState::CommentEnd
            | TokState::CommentEndBang => {
                let (next, consume) =
                    step_comment_state(state, ch, &mut comment_buf, &mut toks, xml_violation);
                state = next;
                if consume {
                    i += adv;
                }
            }
            TokState::Doctype
            | TokState::BeforeDoctypeName
            | TokState::DoctypeName
            | TokState::AfterDoctypeName
            | TokState::AfterDoctypePublicKeyword
            | TokState::BeforeDoctypePublicId
            | TokState::DoctypePublicId(_)
            | TokState::AfterDoctypePublicId
            | TokState::BetweenDoctypeIds
            | TokState::AfterDoctypeSystemKeyword
            | TokState::BeforeDoctypeSystemId
            | TokState::DoctypeSystemId(_)
            | TokState::AfterDoctypeSystemId
            | TokState::BogusDoctype => {
                let (next, step) = step_doctype_state(state, ch, rest, &mut dt, &mut toks);
                state = next;
                i += step;
            }
        }
            if toks.iter().any(|t| !matches!(t, Html5Token::Character(_))) {
                break;
            }
        }

        self.toks = toks;
        self.tag = tag;
        self.dt = dt;
        self.comment_buf = comment_buf;
        self.temp_buf = temp_buf;
        self.state = state;
        self.i = i;
    }
}

fn step_end_tag_name(
    ch: char,
    fallback_state: TokState,
    self_state: TokState,
    last_start: &str,
    tag: &mut Option<TagBuf>,
    temp_buf: &mut String,
    toks: &mut Vec<Html5Token>,
) -> (TokState, bool) {
    let appropriate = !last_start.is_empty()
        && tag.as_ref().is_some_and(|t| t.name == last_start);
    if is_html_ws(ch) && appropriate {
        return (TokState::BeforeAttrName, true);
    }
    if ch == '/' && appropriate {
        return (TokState::SelfClosingStartTag, true);
    }
    if ch == '>' && appropriate {
        if let Some(t) = tag.take() {
            toks.push(t.into_token());
        }
        return (TokState::Data, true);
    }
    if ch.is_ascii_alphabetic() {
        if let Some(t) = tag.as_mut() {
            t.name.push(ch.to_ascii_lowercase());
        }
        temp_buf.push(ch);
        return (self_state, true);
    }
    tag.take();
    push_char_tok(toks, "</");
    push_char_tok(toks, temp_buf);
    temp_buf.clear();
    (fallback_state, false)
}

fn flush_eof(
    state: TokState,
    tag: &mut Option<TagBuf>,
    dt: &mut Option<DoctypeBuf>,
    comment_buf: &mut String,
    temp_buf: &str,
    toks: &mut Vec<Html5Token>,
    xml_violation: bool,
) {
    match state {
        TokState::TagOpen => push_one_char_tok(toks, '<'),
        TokState::EndTagOpen => push_char_tok(toks, "</"),
        TokState::RcdataLessThan | TokState::RawtextLessThan | TokState::ScriptLessThan => {
            push_one_char_tok(toks, '<');
        }
        TokState::RcdataEndTagOpen
        | TokState::RawtextEndTagOpen
        | TokState::ScriptEndTagOpen
        | TokState::ScriptEscapedEndTagOpen => push_char_tok(toks, "</"),
        TokState::RcdataEndTagName
        | TokState::RawtextEndTagName
        | TokState::ScriptEndTagName
        | TokState::ScriptEscapedEndTagName => {
            tag.take();
            push_char_tok(toks, "</");
            push_char_tok(toks, temp_buf);
        }
        TokState::ScriptEscapedLessThan => push_one_char_tok(toks, '<'),
        TokState::CdataBracket => push_one_char_tok(toks, ']'),
        TokState::CdataEnd => push_char_tok(toks, "]]"),
        TokState::BogusComment
        | TokState::CommentStart
        | TokState::CommentStartDash
        | TokState::Comment
        | TokState::CommentLessThan
        | TokState::CommentLessThanBang
        | TokState::CommentLessThanBangDash
        | TokState::CommentLessThanBangDashDash
        | TokState::CommentEndDash
        | TokState::CommentEnd
        | TokState::CommentEndBang => emit_comment(toks, comment_buf, xml_violation),
        TokState::MarkupDeclOpen => {
            comment_buf.clear();
            emit_comment(toks, comment_buf, xml_violation);
        }
        TokState::Doctype | TokState::BeforeDoctypeName => {
            let mut d = DoctypeBuf::new();
            d.force_quirks = true;
            toks.push(d.into_token());
        }
        TokState::DoctypeName
        | TokState::AfterDoctypeName
        | TokState::AfterDoctypePublicKeyword
        | TokState::BeforeDoctypePublicId
        | TokState::DoctypePublicId(_)
        | TokState::AfterDoctypePublicId
        | TokState::BetweenDoctypeIds
        | TokState::AfterDoctypeSystemKeyword
        | TokState::BeforeDoctypeSystemId
        | TokState::DoctypeSystemId(_)
        | TokState::AfterDoctypeSystemId
        | TokState::BogusDoctype => {
            if let Some(mut d) = dt.take() {
                if !matches!(state, TokState::BogusDoctype) {
                    d.force_quirks = true;
                }
                toks.push(d.into_token());
            }
        }
        _ => {}
    }
}
