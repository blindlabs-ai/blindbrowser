use crate::nanbox::JsWord;

pub(crate) enum ProxyTrapLookup {
    NotProxy,
    Trap { target: JsWord, handler: JsWord, trap: JsWord },
    Forward(JsWord),
}

#[derive(Clone, Copy, Debug)]
pub(super) enum ReUnicodeProp {
    Letter,
    Upper,
    Lower,
    Title,
    Mark,
    Number,
    Decimal,
    Punct,
    Symbol,
    Separator,
    Control,
    Ascii,
    Alphabetic,
    WhiteSpace,
    ScriptHan,
    ScriptHiragana,
    ScriptKatakana,
    ScriptLatin,
    ScriptGreek,
    ScriptCyrillic,
    ScriptArabic,
    ScriptHebrew,
    ScriptHangul,
    Any,
}

#[derive(Clone, Debug)]
pub(super) enum ReClassItem {
    Single(u32),
    Range(u32, u32),
    Digit(bool),
    Word(bool),
    Space(bool),
    UnicodeProp { prop: ReUnicodeProp, negated: bool },
    SubClass { negated: bool, items: Vec<ReClassItem> },
    SetOp { op: char, lhs: Vec<ReClassItem>, rhs: Vec<ReClassItem> },
}

#[derive(Clone, Debug)]
pub(super) enum ReOp {
    Char(char),
    Lit(Box<[char]>),
    Any,
    Class { negated: bool, items: Vec<ReClassItem> },
    AnchorStart,
    AnchorEnd,
    WordBound(bool),
    Split(usize, usize),
    Jump(usize),
    SaveStart(usize),
    SaveEnd(usize),
    BackRef(usize),
    Mark(usize),
    CheckProgress(usize),
    Lookahead { positive: bool, ops: Vec<ReOp>, num_marks: usize },
    Lookbehind { positive: bool, ops: Vec<ReOp>, num_marks: usize },
    Match,
}

#[derive(Clone, Copy)]
pub(super) struct ReFlags {
    pub(super) ignore_case: bool,
    pub(super) multiline: bool,
    pub(super) dot_all: bool,
}

pub(crate) type ReGroupSpan = Option<(usize, usize)>;
pub(crate) type ReSpanMatch = (
    usize,
    usize,
    Vec<Option<String>>,
    Vec<ReGroupSpan>,
    Vec<(String, usize)>,
);
