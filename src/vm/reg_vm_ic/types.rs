use crate::nanbox::JsWord;

pub(crate) enum ProxyTrapLookup {
    NotProxy,
    Trap { target: JsWord, handler: JsWord, trap: JsWord },
    Forward(JsWord),
}

#[derive(Clone, Debug)]
pub(super) enum ReClassItem {
    Single(char),
    Range(char, char),
    Digit(bool),
    Word(bool),
    Space(bool),
}

#[derive(Clone, Debug)]
pub(super) enum ReOp {
    Char(char),
    Any,
    Class { negated: bool, items: Vec<ReClassItem> },
    AnchorStart,
    AnchorEnd,
    WordBound(bool),
    Split(usize, usize),
    Jump(usize),
    SaveStart(usize),
    SaveEnd(usize),
    Mark(usize),
    CheckProgress(usize),
    Lookahead { positive: bool, ops: Vec<ReOp>, num_marks: usize },
    Match,
}

#[derive(Clone, Copy)]
pub(super) struct ReFlags {
    pub(super) ignore_case: bool,
    pub(super) multiline: bool,
    pub(super) dot_all: bool,
}

pub(crate) type ReDetailedMatch = (usize, usize, Vec<Option<String>>, Vec<(String, usize)>);
