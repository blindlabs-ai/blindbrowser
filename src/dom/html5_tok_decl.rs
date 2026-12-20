//! WHATWG HTML5 Section 13.2.5 comment, DOCTYPE, and character reference tokenizer states.

use crate::html5_entities::try_decode_entity_into;
use super::html5_tokenizer::{Html5TokState, Html5Token};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TokState {
    Data,
    Rcdata,
    Rawtext,
    ScriptData,
    Plaintext,
    CdataSection,
    CdataBracket,
    CdataEnd,
    TagOpen,
    EndTagOpen,
    TagName,
    RcdataLessThan,
    RcdataEndTagOpen,
    RcdataEndTagName,
    RawtextLessThan,
    RawtextEndTagOpen,
    RawtextEndTagName,
    ScriptLessThan,
    ScriptEndTagOpen,
    ScriptEndTagName,
    ScriptEscapeStart,
    ScriptEscapeStartDash,
    ScriptEscaped,
    ScriptEscapedDash,
    ScriptEscapedDashDash,
    ScriptEscapedLessThan,
    ScriptEscapedEndTagOpen,
    ScriptEscapedEndTagName,
    ScriptDoubleEscapeStart,
    ScriptDoubleEscaped,
    ScriptDoubleEscapedDash,
    ScriptDoubleEscapedDashDash,
    ScriptDoubleEscapedLessThan,
    ScriptDoubleEscapeEnd,
    BeforeAttrName,
    AttrName,
    AfterAttrName,
    BeforeAttrVal,
    AttrValDouble,
    AttrValSingle,
    AttrValUnquoted,
    AfterAttrValQuoted,
    SelfClosingStartTag,
    BogusComment,
    MarkupDeclOpen,
    CommentStart,
    CommentStartDash,
    Comment,
    CommentLessThan,
    CommentLessThanBang,
    CommentLessThanBangDash,
    CommentLessThanBangDashDash,
    CommentEndDash,
    CommentEnd,
    CommentEndBang,
    Doctype,
    BeforeDoctypeName,
    DoctypeName,
    AfterDoctypeName,
    AfterDoctypePublicKeyword,
    BeforeDoctypePublicId,
    DoctypePublicId(u8),
    AfterDoctypePublicId,
    BetweenDoctypeIds,
    AfterDoctypeSystemKeyword,
    BeforeDoctypeSystemId,
    DoctypeSystemId(u8),
    AfterDoctypeSystemId,
    BogusDoctype,
}

impl From<Html5TokState> for TokState {
    fn from(s: Html5TokState) -> Self {
        match s {
            Html5TokState::Data => Self::Data,
            Html5TokState::Rcdata => Self::Rcdata,
            Html5TokState::Rawtext => Self::Rawtext,
            Html5TokState::ScriptData => Self::ScriptData,
            Html5TokState::Plaintext => Self::Plaintext,
            Html5TokState::CdataSection => Self::CdataSection,
        }
    }
}

pub(crate) struct DoctypeBuf {
    pub(crate) name: Option<String>,
    pub(crate) public_id: Option<String>,
    pub(crate) system_id: Option<String>,
    pub(crate) force_quirks: bool,
}

impl DoctypeBuf {
    pub(crate) fn new() -> Self {
        Self {
            name: None,
            public_id: None,
            system_id: None,
            force_quirks: false,
        }
    }

    pub(crate) fn into_token(self) -> Html5Token {
        Html5Token::Doctype {
            name: self.name,
            public_id: self.public_id,
            system_id: self.system_id,
            force_quirks: self.force_quirks,
        }
    }
}

pub(crate) fn is_html_ws(ch: char) -> bool {
    matches!(ch, '\t' | '\n' | '\x0C' | ' ')
}

pub(crate) fn preprocess_input(raw: &str, xml_violation: bool) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut chars = raw.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '\r' {
            if chars.peek() == Some(&'\n') {
                let _ = chars.next();
            }
            out.push('\n');
        } else if xml_violation && ch == '\u{000C}' {
            out.push(' ');
        } else if xml_violation && matches!(ch as u32, 0xFFFE | 0xFFFF | 0xFDD0..=0xFDEF) {
            out.push('\u{FFFD}');
        } else {
            out.push(ch);
        }
    }
    out
}

pub(crate) fn push_char_tok(out: &mut Vec<Html5Token>, s: &str) {
    if s.is_empty() {
        return;
    }
    if let Some(Html5Token::Character(prev)) = out.last_mut() {
        prev.push_str(s);
    } else {
        out.push(Html5Token::Character(s.to_string()));
    }
}

pub(crate) fn push_one_char_tok(out: &mut Vec<Html5Token>, ch: char) {
    if let Some(Html5Token::Character(prev)) = out.last_mut() {
        prev.push(ch);
    } else {
        let mut s = String::with_capacity(ch.len_utf8());
        s.push(ch);
        out.push(Html5Token::Character(s));
    }
}

pub(crate) fn decode_amp_or_push(
    src: &str,
    amp_pos: usize,
    in_attr: bool,
    buf: Option<&mut String>,
    toks: &mut Vec<Html5Token>,
) -> usize {
    let mut tmp = String::new();
    if let Some(next_i) = try_decode_entity_into(src, amp_pos, in_attr, &mut tmp) {
        if let Some(target) = buf {
            target.push_str(&tmp);
        } else {
            push_char_tok(toks, &tmp);
        }
        next_i
    } else {
        if let Some(target) = buf {
            target.push('&');
        } else {
            push_one_char_tok(toks, '&');
        }
        amp_pos.saturating_add(1)
    }
}

pub(crate) fn emit_comment(toks: &mut Vec<Html5Token>, buf: &mut String, xml_violation: bool) {
    let text = if xml_violation && buf.contains("--") {
        buf.replace("--", "- -")
    } else {
        buf.clone()
    };
    buf.clear();
    toks.push(Html5Token::Comment(text));
}

pub(crate) fn step_comment_state(
    state: TokState,
    ch: char,
    comment_buf: &mut String,
    toks: &mut Vec<Html5Token>,
    xml_violation: bool,
) -> (TokState, bool) {
    match state {
        TokState::BogusComment => match ch {
            '>' => {
                emit_comment(toks, comment_buf, xml_violation);
                (TokState::Data, true)
            }
            '\0' => {
                comment_buf.push('\u{FFFD}');
                (TokState::BogusComment, true)
            }
            _ => {
                comment_buf.push(ch);
                (TokState::BogusComment, true)
            }
        },
        TokState::CommentStart => match ch {
            '-' => (TokState::CommentStartDash, true),
            '>' => {
                emit_comment(toks, comment_buf, xml_violation);
                (TokState::Data, true)
            }
            _ => (TokState::Comment, false),
        },
        TokState::CommentStartDash => match ch {
            '-' => (TokState::CommentEnd, true),
            '>' => {
                emit_comment(toks, comment_buf, xml_violation);
                (TokState::Data, true)
            }
            _ => {
                comment_buf.push('-');
                (TokState::Comment, false)
            }
        },
        TokState::Comment => match ch {
            '<' => {
                comment_buf.push('<');
                (TokState::CommentLessThan, true)
            }
            '-' => (TokState::CommentEndDash, true),
            '\0' => {
                comment_buf.push('\u{FFFD}');
                (TokState::Comment, true)
            }
            _ => {
                comment_buf.push(ch);
                (TokState::Comment, true)
            }
        },
        TokState::CommentLessThan => match ch {
            '!' => {
                comment_buf.push('!');
                (TokState::CommentLessThanBang, true)
            }
            '<' => {
                comment_buf.push('<');
                (TokState::CommentLessThan, true)
            }
            _ => (TokState::Comment, false),
        },
        TokState::CommentLessThanBang => match ch {
            '-' => (TokState::CommentLessThanBangDash, true),
            _ => (TokState::Comment, false),
        },
        TokState::CommentLessThanBangDash => match ch {
            '-' => (TokState::CommentLessThanBangDashDash, true),
            _ => (TokState::CommentEndDash, false),
        },
        TokState::CommentLessThanBangDashDash => (TokState::CommentEnd, false),
        TokState::CommentEndDash => match ch {
            '-' => (TokState::CommentEnd, true),
            _ => {
                comment_buf.push('-');
                (TokState::Comment, false)
            }
        },
        TokState::CommentEnd => match ch {
            '>' => {
                emit_comment(toks, comment_buf, xml_violation);
                (TokState::Data, true)
            }
            '!' => (TokState::CommentEndBang, true),
            '-' => {
                comment_buf.push('-');
                (TokState::CommentEnd, true)
            }
            _ => {
                comment_buf.push_str("--");
                (TokState::Comment, false)
            }
        },
        TokState::CommentEndBang => match ch {
            '-' => {
                comment_buf.push_str("--!");
                (TokState::CommentEndDash, true)
            }
            '>' => {
                emit_comment(toks, comment_buf, xml_violation);
                (TokState::Data, true)
            }
            _ => {
                comment_buf.push_str("--!");
                (TokState::Comment, false)
            }
        },
        _ => (state, true),
    }
}

fn finish_doctype(dt: &mut Option<DoctypeBuf>, toks: &mut Vec<Html5Token>) {
    if let Some(d) = dt.take() {
        toks.push(d.into_token());
    }
}

fn start_doctype_id(
    dt: &mut Option<DoctypeBuf>,
    ch: char,
    is_public: bool,
    next_id_state: fn(u8) -> TokState,
    toks: &mut Vec<Html5Token>,
) -> (TokState, bool) {
    if ch == '"' || ch == '\'' {
        if let Some(d) = dt.as_mut() {
            let slot = if is_public {
                &mut d.public_id
            } else {
                &mut d.system_id
            };
            *slot = Some(String::new());
        }
        return (next_id_state(ch as u8), true);
    }
    if ch == '>' {
        if let Some(d) = dt.as_mut() {
            d.force_quirks = true;
        }
        finish_doctype(dt, toks);
        return (TokState::Data, true);
    }
    if let Some(d) = dt.as_mut() {
        d.force_quirks = true;
    }
    (TokState::BogusDoctype, false)
}

fn step_doctype_id_quoted(
    dt: &mut Option<DoctypeBuf>,
    ch: char,
    quote: u8,
    is_public: bool,
    after_state: TokState,
    toks: &mut Vec<Html5Token>,
) -> (TokState, bool) {
    if ch as u32 == quote as u32 {
        return (after_state, true);
    }
    if ch == '>' {
        if let Some(d) = dt.as_mut() {
            d.force_quirks = true;
        }
        finish_doctype(dt, toks);
        return (TokState::Data, true);
    }
    let out_ch = if ch == '\0' { '\u{FFFD}' } else { ch };
    if let Some(d) = dt.as_mut() {
        let slot = if is_public {
            &mut d.public_id
        } else {
            &mut d.system_id
        };
        if let Some(s) = slot.as_mut() {
            s.push(out_ch);
        }
    }
    (
        if is_public {
            TokState::DoctypePublicId(quote)
        } else {
            TokState::DoctypeSystemId(quote)
        },
        true,
    )
}

pub(crate) fn step_doctype_state(
    state: TokState,
    ch: char,
    rest: &str,
    dt: &mut Option<DoctypeBuf>,
    toks: &mut Vec<Html5Token>,
) -> (TokState, usize) {
    let adv = ch.len_utf8();
    match state {
        TokState::Doctype => {
            if is_html_ws(ch) {
                (TokState::BeforeDoctypeName, adv)
            } else {
                (TokState::BeforeDoctypeName, 0)
            }
        }
        TokState::BeforeDoctypeName => {
            if is_html_ws(ch) {
                (TokState::BeforeDoctypeName, adv)
            } else if ch == '>' {
                let mut d = DoctypeBuf::new();
                d.force_quirks = true;
                toks.push(d.into_token());
                (TokState::Data, adv)
            } else {
                let mut d = DoctypeBuf::new();
                let first = if ch == '\0' {
                    '\u{FFFD}'
                } else {
                    ch.to_ascii_lowercase()
                };
                d.name = Some(first.to_string());
                *dt = Some(d);
                (TokState::DoctypeName, adv)
            }
        }
        TokState::DoctypeName => {
            if is_html_ws(ch) {
                (TokState::AfterDoctypeName, adv)
            } else if ch == '>' {
                finish_doctype(dt, toks);
                (TokState::Data, adv)
            } else {
                let out_ch = if ch == '\0' {
                    '\u{FFFD}'
                } else {
                    ch.to_ascii_lowercase()
                };
                if let Some(d) = dt.as_mut() {
                    d.name.get_or_insert_with(String::new).push(out_ch);
                }
                (TokState::DoctypeName, adv)
            }
        }
        TokState::AfterDoctypeName => {
            if is_html_ws(ch) {
                (TokState::AfterDoctypeName, adv)
            } else if ch == '>' {
                finish_doctype(dt, toks);
                (TokState::Data, adv)
            } else if rest
                .get(..6)
                .is_some_and(|s| s.eq_ignore_ascii_case("public"))
            {
                (TokState::AfterDoctypePublicKeyword, 6)
            } else if rest
                .get(..6)
                .is_some_and(|s| s.eq_ignore_ascii_case("system"))
            {
                (TokState::AfterDoctypeSystemKeyword, 6)
            } else {
                if let Some(d) = dt.as_mut() {
                    d.force_quirks = true;
                }
                (TokState::BogusDoctype, 0)
            }
        }
        TokState::AfterDoctypePublicKeyword | TokState::BeforeDoctypePublicId => {
            if is_html_ws(ch) {
                (TokState::BeforeDoctypePublicId, adv)
            } else {
                let (next, consume) =
                    start_doctype_id(dt, ch, true, TokState::DoctypePublicId, toks);
                (next, if consume { adv } else { 0 })
            }
        }
        TokState::DoctypePublicId(q) => {
            let (next, consume) =
                step_doctype_id_quoted(dt, ch, q, true, TokState::AfterDoctypePublicId, toks);
            (next, if consume { adv } else { 0 })
        }
        TokState::AfterDoctypePublicId | TokState::BetweenDoctypeIds => {
            if is_html_ws(ch) {
                (TokState::BetweenDoctypeIds, adv)
            } else if ch == '>' {
                finish_doctype(dt, toks);
                (TokState::Data, adv)
            } else {
                let (next, consume) =
                    start_doctype_id(dt, ch, false, TokState::DoctypeSystemId, toks);
                (next, if consume { adv } else { 0 })
            }
        }
        TokState::AfterDoctypeSystemKeyword | TokState::BeforeDoctypeSystemId => {
            if is_html_ws(ch) {
                (TokState::BeforeDoctypeSystemId, adv)
            } else {
                let (next, consume) =
                    start_doctype_id(dt, ch, false, TokState::DoctypeSystemId, toks);
                (next, if consume { adv } else { 0 })
            }
        }
        TokState::DoctypeSystemId(q) => {
            let (next, consume) =
                step_doctype_id_quoted(dt, ch, q, false, TokState::AfterDoctypeSystemId, toks);
            (next, if consume { adv } else { 0 })
        }
        TokState::AfterDoctypeSystemId => {
            if is_html_ws(ch) {
                (TokState::AfterDoctypeSystemId, adv)
            } else if ch == '>' {
                finish_doctype(dt, toks);
                (TokState::Data, adv)
            } else {
                (TokState::BogusDoctype, 0)
            }
        }
        TokState::BogusDoctype => {
            if ch == '>' {
                finish_doctype(dt, toks);
                (TokState::Data, adv)
            } else {
                (TokState::BogusDoctype, adv)
            }
        }
        _ => (state, adv),
    }
}
