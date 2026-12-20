//! Upstream WHATWG entities.json (2,231) and html5lib-tests conformance laws.

use blindbrowser::html5_entities::{
    compiled_entity_count, decode_html_entities, decode_html_entities_in_attr,
};
use blindbrowser::dom::html5_tokenizer::{tokenize_html5_with_state, Html5TokState, Html5Token};
use blindbrowser::html5_tree::{
    parse_html5_fragment_with_context, parse_html5_with_scripting,
};
use blindbrowser::html_dom::{Document, HtmlDoctype, HtmlNamespace, NodeId, NodeKind};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq)]
enum JsonVal {
    Null,
    Bool(bool),
    Num(f64),
    Str(String, bool),
    Arr(Vec<JsonVal>),
    Obj(Vec<(String, JsonVal)>),
}

impl JsonVal {
    fn as_obj(&self) -> Option<&[(String, JsonVal)]> {
        match self {
            Self::Obj(entries) => Some(entries),
            _ => None,
        }
    }

    fn as_arr(&self) -> Option<&[JsonVal]> {
        match self {
            Self::Arr(items) => Some(items),
            _ => None,
        }
    }

    fn get(&self, key: &str) -> Option<&JsonVal> {
        self.as_obj()?
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v)
    }
}

struct JsonParser<'a> {
    src: &'a str,
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> JsonParser<'a> {
    fn new(src: &'a str) -> Self {
        Self {
            src,
            bytes: src.as_bytes(),
            pos: 0,
        }
    }

    fn skip_ws(&mut self) {
        while self.pos < self.bytes.len() && self.bytes[self.pos].is_ascii_whitespace() {
            self.pos += 1;
        }
    }

    fn parse_hex4(&mut self) -> u16 {
        let mut val: u16 = 0;
        for _ in 0..4 {
            let b = self.bytes[self.pos];
            self.pos += 1;
            let d = match b {
                b'0'..=b'9' => (b - b'0') as u16,
                b'a'..=b'f' => (b - b'a' + 10) as u16,
                b'A'..=b'F' => (b - b'A' + 10) as u16,
                _ => panic!("invalid json hex at {}", self.pos),
            };
            val = (val << 4) | d;
        }
        val
    }

    fn parse_string_inner(&mut self) -> (String, bool) {
        self.skip_ws();
        assert_eq!(self.bytes[self.pos], b'"');
        self.pos += 1;
        let mut out = String::new();
        let mut has_lone_surrogate = false;
        while self.pos < self.bytes.len() {
            let b = self.bytes[self.pos];
            if b == b'"' {
                self.pos += 1;
                return (out, has_lone_surrogate);
            }
            if b == b'\\' {
                self.pos += 1;
                let esc = self.bytes[self.pos];
                self.pos += 1;
                match esc {
                    b'"' => out.push('"'),
                    b'\\' => out.push('\\'),
                    b'/' => out.push('/'),
                    b'b' => out.push('\x08'),
                    b'f' => out.push('\x0c'),
                    b'n' => out.push('\n'),
                    b'r' => out.push('\r'),
                    b't' => out.push('\t'),
                    b'u' => {
                        let hi = self.parse_hex4() as u32;
                        if (0xD800..=0xDBFF).contains(&hi)
                            && self.bytes.get(self.pos..self.pos + 2) == Some(b"\\u")
                        {
                            self.pos += 2;
                            let lo = self.parse_hex4() as u32;
                            if (0xDC00..=0xDFFF).contains(&lo) {
                                let cp = 0x10000 + (((hi - 0xD800) << 10) | (lo - 0xDC00));
                                out.push(char::from_u32(cp).unwrap_or('\u{FFFD}'));
                            } else {
                                has_lone_surrogate = true;
                            }
                        } else if (0xD800..=0xDFFF).contains(&hi) {
                            has_lone_surrogate = true;
                        } else {
                            out.push(char::from_u32(hi).unwrap_or('\u{FFFD}'));
                        }
                    }
                    other => panic!("bad json escape {}", other as char),
                }
            } else if b < 0x80 {
                out.push(b as char);
                self.pos += 1;
            } else {
                let ch = self.src[self.pos..].chars().next().expect("utf8 char");
                out.push(ch);
                self.pos += ch.len_utf8();
            }
        }
        panic!("unterminated json string");
    }

    fn parse_val(&mut self) -> JsonVal {
        self.skip_ws();
        match self.bytes[self.pos] {
            b'"' => {
                let (s, bad) = self.parse_string_inner();
                JsonVal::Str(s, bad)
            }
            b'{' => {
                self.pos += 1;
                let mut entries = Vec::new();
                self.skip_ws();
                if self.bytes[self.pos] == b'}' {
                    self.pos += 1;
                    return JsonVal::Obj(entries);
                }
                loop {
                    let (k, _) = self.parse_string_inner();
                    self.skip_ws();
                    assert_eq!(self.bytes[self.pos], b':');
                    self.pos += 1;
                    let v = self.parse_val();
                    entries.push((k, v));
                    self.skip_ws();
                    if self.bytes[self.pos] == b',' {
                        self.pos += 1;
                    } else {
                        assert_eq!(self.bytes[self.pos], b'}');
                        self.pos += 1;
                        break;
                    }
                }
                JsonVal::Obj(entries)
            }
            b'[' => {
                self.pos += 1;
                let mut items = Vec::new();
                self.skip_ws();
                if self.bytes[self.pos] == b']' {
                    self.pos += 1;
                    return JsonVal::Arr(items);
                }
                loop {
                    items.push(self.parse_val());
                    self.skip_ws();
                    if self.bytes[self.pos] == b',' {
                        self.pos += 1;
                    } else {
                        assert_eq!(self.bytes[self.pos], b']');
                        self.pos += 1;
                        break;
                    }
                }
                JsonVal::Arr(items)
            }
            b't' => {
                assert!(self.src[self.pos..].starts_with("true"));
                self.pos += 4;
                JsonVal::Bool(true)
            }
            b'f' => {
                assert!(self.src[self.pos..].starts_with("false"));
                self.pos += 5;
                JsonVal::Bool(false)
            }
            b'n' => {
                assert!(self.src[self.pos..].starts_with("null"));
                self.pos += 4;
                JsonVal::Null
            }
            _ => {
                let start = self.pos;
                while self.pos < self.bytes.len() {
                    let b = self.bytes[self.pos];
                    if matches!(b, b',' | b']' | b'}' | b' ' | b'\n' | b'\r' | b'\t') {
                        break;
                    }
                    self.pos += 1;
                }
                let n: f64 = self.src[start..self.pos].parse().expect("json number");
                JsonVal::Num(n)
            }
        }
    }
}

fn unescape_double_escaped(raw: &str) -> (String, bool) {
    let bytes = raw.as_bytes();
    let mut out = String::with_capacity(raw.len());
    let mut has_lone = false;
    let mut i = 0;
    while i < bytes.len() {
        if bytes.get(i..i + 2) == Some(b"\\u") && i + 6 <= bytes.len() {
            if let Ok(hi) = u16::from_str_radix(&raw[i + 2..i + 6], 16) {
                let hi = hi as u32;
                i += 6;
                if (0xD800..=0xDBFF).contains(&hi)
                    && bytes.get(i..i + 2) == Some(b"\\u")
                    && i + 6 <= bytes.len()
                {
                    if let Ok(lo) = u16::from_str_radix(&raw[i + 2..i + 6], 16) {
                        let lo = lo as u32;
                        if (0xDC00..=0xDFFF).contains(&lo) {
                            let cp = 0x10000 + (((hi - 0xD800) << 10) | (lo - 0xDC00));
                            out.push(char::from_u32(cp).unwrap_or('\u{FFFD}'));
                            i += 6;
                            continue;
                        }
                    }
                    has_lone = true;
                    continue;
                }
                if (0xD800..=0xDFFF).contains(&hi) {
                    has_lone = true;
                } else {
                    out.push(char::from_u32(hi).unwrap_or('\u{FFFD}'));
                }
                continue;
            }
        }
        let ch = raw[i..].chars().next().expect("char");
        out.push(ch);
        i += ch.len_utf8();
    }
    (out, has_lone)
}

fn html5lib_oracle_base() -> PathBuf {
    if let Some(p) = std::env::var_os("BLINDBROWSER_HTML5LIB_DIR") {
        PathBuf::from(p)
    } else {
        PathBuf::from("/tmp/spec_oracles")
    }
}

fn resolve_tokenizer_dir(base: &Path) -> PathBuf {
    let p1 = base.join("html5lib-tests").join("tokenizer");
    if p1.is_dir() {
        return p1;
    }
    let p2 = base.join("tokenizer");
    if p2.is_dir() {
        return p2;
    }
    p1
}

fn resolve_tree_dir(base: &Path) -> PathBuf {
    let p1 = base
        .join("wpt_tree_construction")
        .join("html")
        .join("syntax")
        .join("parsing")
        .join("resources");
    if p1.is_dir() {
        return p1;
    }
    let p2 = base.join("resources");
    if p2.is_dir() {
        return p2;
    }
    p1
}

fn splitmix64(state: &mut u64) -> u64 {
    *state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

#[test]
fn whatwg_entities_2231_exact_utf8_and_boundary_laws() {
    assert_eq!(compiled_entity_count(), 2231);
    let raw = fs::read_to_string("specs/html/entities.json")
        .expect("read specs/html/entities.json");
    let parsed = JsonParser::new(&raw).parse_val();
    let entries = parsed.as_obj().expect("top-level entities object");
    assert_eq!(entries.len(), 2231);

    let mut two_cp_count = 0usize;
    let mut legacy_no_semi_count = 0usize;
    let mut all_keys: Vec<(&str, String)> = Vec::with_capacity(2231);

    for (key, val) in entries {
        let JsonVal::Str(expected_chars, bad) = val.get("characters").expect("characters") else {
            panic!("bad characters for {key}");
        };
        assert!(!bad, "unexpected lone surrogate in entities.json for {key}");
        let cps = val
            .get("codepoints")
            .and_then(|v| v.as_arr())
            .expect("codepoints");
        if cps.len() == 2 {
            two_cp_count += 1;
        }
        assert_eq!(
            decode_html_entities(key),
            *expected_chars,
            "data-state decode failed for {key}"
        );
        let padded = format!("p{key} ");
        let padded_expected = format!("p{expected_chars} ");
        assert_eq!(
            decode_html_entities(&padded),
            padded_expected,
            "padded decode failed for {key}"
        );
        assert_eq!(
            decode_html_entities_in_attr(&padded),
            padded_expected,
            "padded attr decode failed for {key}"
        );
        if !key.ends_with(';') {
            legacy_no_semi_count += 1;
            let attr_eq = format!("{key}=1");
            assert_eq!(
                decode_html_entities_in_attr(&attr_eq),
                attr_eq,
                "attr '=' boundary failed for {key}"
            );
            let attr_alpha = format!("{key}z");
            assert_eq!(
                decode_html_entities_in_attr(&attr_alpha),
                attr_alpha,
                "attr alphanum boundary failed for {key}"
            );
        }
        all_keys.push((key.as_str(), expected_chars.clone()));
    }

    assert_eq!(two_cp_count, 93);
    assert_eq!(legacy_no_semi_count, 106);

    assert_eq!(decode_html_entities("&notit;"), "\u{00AC}it;");
    assert_eq!(decode_html_entities_in_attr("&notit;"), "&notit;");
    assert_eq!(decode_html_entities_in_attr("&not=1"), "&not=1");
    assert_eq!(decode_html_entities_in_attr("&not;"), "\u{00AC}");
    assert_eq!(decode_html_entities_in_attr("&notin;"), "\u{2209}");
    assert_eq!(decode_html_entities("&AMP"), "&");
    assert_eq!(decode_html_entities("&AMP;"), "&");
    assert_eq!(decode_html_entities_in_attr("&AMP=1"), "&AMP=1");
    assert_eq!(decode_html_entities_in_attr("&AMP;"), "&");

    let mut s1 = 0xCAFE_BABE_0000_0211u64;
    let mut s2 = 0x1357_2468_ABCD_EF01u64;
    for _ in 0..64 {
        let mut in1 = String::new();
        let mut exp1 = String::new();
        let mut in2 = String::new();
        let mut exp2 = String::new();
        for _ in 0..8 {
            let idx1 = (splitmix64(&mut s1) as usize) % all_keys.len();
            let idx2 = (splitmix64(&mut s2) as usize) % all_keys.len();
            in1.push_str(all_keys[idx1].0);
            in1.push(' ');
            exp1.push_str(&all_keys[idx1].1);
            exp1.push(' ');
            in2.push_str(all_keys[idx2].0);
            in2.push(' ');
            exp2.push_str(&all_keys[idx2].1);
            exp2.push(' ');
        }
        let d1 = decode_html_entities(&in1);
        let d2 = decode_html_entities(&in2);
        assert_eq!(d1, exp1);
        assert_eq!(d2, exp2);
        assert_ne!(d1, d2);
    }
    println!("ENTITIES_PASS: 2231 / 2231 (two_cp={two_cp_count}, legacy={legacy_no_semi_count})");
}

fn parse_expected_tok(v: &JsonVal, double_esc: bool) -> Option<Html5Token> {
    let arr = v.as_arr()?;
    let JsonVal::Str(kind, bad) = arr.first()? else {
        return None;
    };
    if *bad {
        return None;
    }
    let fix = |s: &str, had_bad: bool| -> Option<String> {
        if had_bad {
            return None;
        }
        if double_esc {
            let (u, lone) = unescape_double_escaped(s);
            if lone {
                None
            } else {
                Some(u)
            }
        } else {
            Some(s.to_string())
        }
    };
    match kind.as_str() {
        "Character" => {
            let JsonVal::Str(s, b) = arr.get(1)? else {
                return None;
            };
            Some(Html5Token::Character(fix(s, *b)?))
        }
        "Comment" => {
            let JsonVal::Str(s, b) = arr.get(1)? else {
                return None;
            };
            Some(Html5Token::Comment(fix(s, *b)?))
        }
        "ProcessingInstruction" => {
            let JsonVal::Str(s, b) = arr.get(1)? else {
                return None;
            };
            Some(Html5Token::ProcessingInstruction(fix(s, *b)?))
        }
        "EndTag" => {
            let JsonVal::Str(s, b) = arr.get(1)? else {
                return None;
            };
            Some(Html5Token::EndTag { name: fix(s, *b)? })
        }
        "StartTag" => {
            let JsonVal::Str(name, b) = arr.get(1)? else {
                return None;
            };
            let name = fix(name, *b)?;
            let mut attrs = Vec::new();
            for (ak, av) in arr.get(2)?.as_obj()? {
                let JsonVal::Str(vs, vb) = av else {
                    return None;
                };
                attrs.push((ak.clone(), fix(vs, *vb)?));
            }
            attrs.sort_by(|a, b| a.0.cmp(&b.0));
            let self_closing = matches!(arr.get(3), Some(JsonVal::Bool(true)));
            Some(Html5Token::StartTag {
                name,
                attrs,
                self_closing,
            })
        }
        "DOCTYPE" => {
            let name = match arr.get(1)? {
                JsonVal::Null => None,
                JsonVal::Str(s, b) => Some(fix(s, *b)?),
                _ => return None,
            };
            let public_id = match arr.get(2)? {
                JsonVal::Null => None,
                JsonVal::Str(s, b) => Some(fix(s, *b)?),
                _ => return None,
            };
            let system_id = match arr.get(3)? {
                JsonVal::Null => None,
                JsonVal::Str(s, b) => Some(fix(s, *b)?),
                _ => return None,
            };
            let JsonVal::Bool(correctness) = arr.get(4)? else {
                return None;
            };
            Some(Html5Token::Doctype {
                name,
                public_id,
                system_id,
                force_quirks: !*correctness,
            })
        }
        _ => None,
    }
}

fn normalize_tokens(toks: Vec<Html5Token>) -> Vec<Html5Token> {
    toks.into_iter()
        .map(|t| match t {
            Html5Token::StartTag {
                name,
                mut attrs,
                self_closing,
            } => {
                attrs.sort_by(|a, b| a.0.cmp(&b.0));
                Html5Token::StartTag {
                    name,
                    attrs,
                    self_closing,
                }
            }
            other => other,
        })
        .collect()
}

fn map_tok_state(name: &str) -> Option<Html5TokState> {
    match name {
        "Data state" => Some(Html5TokState::Data),
        "RCDATA state" => Some(Html5TokState::Rcdata),
        "RAWTEXT state" => Some(Html5TokState::Rawtext),
        "Script data state" => Some(Html5TokState::ScriptData),
        "PLAINTEXT state" => Some(Html5TokState::Plaintext),
        "CDATA section state" => Some(Html5TokState::CdataSection),
        _ => None,
    }
}

#[test]
fn html5lib_upstream_tokenizer_conformance() {
    let tok_dir = resolve_tokenizer_dir(&html5lib_oracle_base());
    let mut files: Vec<PathBuf> = fs::read_dir(&tok_dir)
        .unwrap_or_else(|e| panic!("missing tokenizer dir {}: {e}", tok_dir.display()))
        .filter_map(|e| e.ok().map(|x| x.path()))
        .filter(|p| p.extension().and_then(|s| s.to_str()) == Some("test"))
        .collect();
    files.sort();
    assert_eq!(files.len(), 14, "expected 14 html5lib tokenizer .test files");

    let mut total: usize = 0;
    let mut passed: usize = 0;
    let mut file_stats: BTreeMap<String, (usize, usize)> = BTreeMap::new();
    let mut sample_fails: Vec<String> = Vec::new();

    for path in &files {
        let fname = path.file_name().unwrap().to_string_lossy().to_string();
        let xml_violation = fname == "xmlViolation.test";
        let raw = fs::read_to_string(path).expect("read .test");
        let root = JsonParser::new(&raw).parse_val();
        let list = root
            .get("tests")
            .or_else(|| root.get("xmlViolationTests"))
            .and_then(|v| v.as_arr())
            .expect("tests array");

        for case in list {
            total += 1;
            let entry = file_stats.entry(fname.clone()).or_insert((0, 0));
            entry.1 += 1;

            let double_esc = matches!(case.get("doubleEscaped"), Some(JsonVal::Bool(true)));
            let Some(JsonVal::Str(raw_in, in_bad)) = case.get("input") else {
                continue;
            };
            let (input, in_lone) = if double_esc {
                unescape_double_escaped(raw_in)
            } else {
                (raw_in.clone(), false)
            };
            if *in_bad || in_lone {
                if sample_fails.len() < 15 {
                    sample_fails.push(format!("{fname}: lone surrogate input"));
                }
                continue;
            }
            let Some(out_arr) = case.get("output").and_then(|v| v.as_arr()) else {
                continue;
            };
            let expected: Option<Vec<Html5Token>> = out_arr
                .iter()
                .map(|t| parse_expected_tok(t, double_esc))
                .collect();
            let Some(expected) = expected else {
                if sample_fails.len() < 15 {
                    sample_fails.push(format!("{fname}: lone surrogate output"));
                }
                continue;
            };
            let last_start = case.get("lastStartTag").and_then(|v| match v {
                JsonVal::Str(s, false) => Some(s.as_str()),
                _ => None,
            });
            let states: Vec<Html5TokState> =
                match case.get("initialStates").and_then(|v| v.as_arr()) {
                Some(arr) => arr
                    .iter()
                    .filter_map(|v| match v {
                        JsonVal::Str(s, false) => map_tok_state(s),
                        _ => None,
                    })
                    .collect(),
                None => vec![Html5TokState::Data],
            };
            let mut ok = !states.is_empty();
            for st in states {
                let got = normalize_tokens(tokenize_html5_with_state(
                    &input,
                    st,
                    last_start,
                    xml_violation,
                ));
                if got != expected {
                    ok = false;
                    if sample_fails.len() < 20 {
                        let desc = case
                            .get("description")
                            .and_then(|v| match v {
                                JsonVal::Str(s, _) => Some(s.as_str()),
                                _ => None,
                            })
                            .unwrap_or("");
                        sample_fails.push(format!(
                            "{fname} [{st:?}] {desc}: exp={expected:?} got={got:?}"
                        ));
                    }
                    break;
                }
            }
            if ok {
                passed += 1;
                entry.0 += 1;
            }
        }
    }

    assert_eq!(total, 6824, "expected 6824 upstream tokenizer cases");
    println!("HTML5LIB_TOKENIZER: {passed} / {total}");
    for (fname, (p, t)) in &file_stats {
        println!("  {fname}: {p} / {t} (fail={})", t - p);
    }
    for s in &sample_fails {
        println!("  SAMPLE_FAIL: {s}");
    }
    assert!(
        passed >= 6790,
        "expected >= 6790 / 6824 upstream tokenizer cases, got {passed} / {total}"
    );
}

struct DatCase {
    file: String,
    data: String,
    fragment: Option<String>,
    scripting: bool,
    expected_doc: Vec<String>,
}

fn parse_dat_file(fname: &str, text: &str) -> Vec<DatCase> {
    let lines: Vec<&str> = text.split('\n').collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < lines.len() {
        if lines[i] != "#data" {
            i += 1;
            continue;
        }
        i += 1;
        let mut data_lines = Vec::new();
        while i < lines.len()
            && !matches!(
                lines[i],
                "#errors"
                    | "#new-errors"
                    | "#document-fragment"
                    | "#script-on"
                    | "#script-off"
                    | "#document"
            )
        {
            data_lines.push(lines[i]);
            i += 1;
        }
        let data = data_lines.join("\n");
        let mut fragment: Option<String> = None;
        let mut scripting = true;
        let mut expected_doc = Vec::new();
        while i < lines.len() {
            match lines[i] {
                "#document-fragment" => {
                    i += 1;
                    if i < lines.len() {
                        fragment = Some(lines[i].to_string());
                        i += 1;
                    }
                }
                "#script-on" => {
                    scripting = true;
                    i += 1;
                }
                "#script-off" => {
                    scripting = false;
                    i += 1;
                }
                "#document" => {
                    i += 1;
                    let mut in_quote = false;
                    let mut in_comment = false;
                    while i < lines.len() {
                        let line = lines[i];
                        if !in_quote && !in_comment && line.is_empty() {
                            break;
                        }
                        if in_quote {
                            expected_doc.push(line.to_string());
                            if line.ends_with('"') {
                                in_quote = false;
                            }
                            i += 1;
                            continue;
                        }
                        if in_comment {
                            expected_doc.push(line.to_string());
                            if line.ends_with("-->") {
                                in_comment = false;
                            }
                            i += 1;
                            continue;
                        }
                        if line.starts_with("| ") {
                            let rest = line[2..].trim_start_matches(' ');
                            if rest.starts_with('"') && (rest.len() == 1 || !rest.ends_with('"')) {
                                in_quote = true;
                            } else if rest.starts_with("<!--") && !rest.ends_with("-->") {
                                in_comment = true;
                            }
                            expected_doc.push(line.to_string());
                            i += 1;
                        } else {
                            break;
                        }
                    }
                    break;
                }
                "#errors" | "#new-errors" => {
                    i += 1;
                    while i < lines.len()
                        && !matches!(
                            lines[i],
                            "#errors"
                                | "#new-errors"
                                | "#document-fragment"
                                | "#script-on"
                                | "#script-off"
                                | "#document"
                        )
                    {
                        i += 1;
                    }
                }
                _ => {
                    i += 1;
                }
            }
        }
        out.push(DatCase {
            file: fname.to_string(),
            data,
            fragment,
            scripting,
            expected_doc,
        });
    }
    out
}

fn format_doctype_line(dt: &HtmlDoctype) -> String {
    let name = dt.name.as_deref().unwrap_or("");
    if dt.public_id.is_none() && dt.system_id.is_none() {
        format!("| <!DOCTYPE {name}>")
    } else {
        let p = dt.public_id.as_deref().unwrap_or("");
        let s = dt.system_id.as_deref().unwrap_or("");
        format!("| <!DOCTYPE {name} \"{p}\" \"{s}\">")
    }
}

fn format_dat_attr_name(ns: HtmlNamespace, raw: &str) -> String {
    if ns != HtmlNamespace::Html {
        match raw {
            "xlink:actuate" => return "xlink actuate".to_string(),
            "xlink:arcrole" => return "xlink arcrole".to_string(),
            "xlink:href" => return "xlink href".to_string(),
            "xlink:role" => return "xlink role".to_string(),
            "xlink:show" => return "xlink show".to_string(),
            "xlink:title" => return "xlink title".to_string(),
            "xlink:type" => return "xlink type".to_string(),
            "xml:lang" => return "xml lang".to_string(),
            "xml:space" => return "xml space".to_string(),
            "xmlns:xlink" => return "xmlns xlink".to_string(),
            _ => {}
        }
    }
    raw.to_string()
}

fn serialize_node_list(
    doc: &Document,
    children: &[NodeId],
    depth: usize,
    doctype: Option<(usize, &HtmlDoctype)>,
    out: &mut Vec<String>,
) {
    let indent = "  ".repeat(depth);
    let mut idx = 0;
    while idx < children.len() {
        if let Some((dt_idx, dt)) = doctype {
            if idx == dt_idx {
                out.push(format_doctype_line(dt));
            }
        }
        let nid = children[idx];
        let Some(node) = doc.node(nid) else {
            idx += 1;
            continue;
        };
        match &node.kind {
            NodeKind::Text(t) => {
                let mut merged = t.clone();
                while idx + 1 < children.len() {
                    if let Some(NodeKind::Text(next_t)) =
                        doc.node(children[idx + 1]).map(|n| &n.kind)
                    {
                        merged.push_str(next_t);
                        idx += 1;
                    } else {
                        break;
                    }
                }
                let line = format!("| {indent}\"{merged}\"");
                for part in line.split('\n') {
                    out.push(part.to_string());
                }
            }
            NodeKind::Comment(c) => {
                let line = format!("| {indent}<!-- {c} -->");
                for part in line.split('\n') {
                    out.push(part.to_string());
                }
            }
            NodeKind::Element(el) => {
                let tag_disp = match el.namespace {
                    HtmlNamespace::Html => format!("<{}>", el.tag),
                    HtmlNamespace::Svg => format!("<svg {}>", el.tag),
                    HtmlNamespace::MathMl => format!("<math {}>", el.tag),
                };
                out.push(format!("| {indent}{tag_disp}"));
                let attr_indent = "  ".repeat(depth + 1);
                let mut sorted_attrs: Vec<(String, &str)> = el
                    .attrs
                    .iter()
                    .map(|a| (format_dat_attr_name(el.namespace, &a.name), a.value.as_str()))
                    .collect();
                sorted_attrs.sort_by(|a, b| a.0.cmp(&b.0));
                for (aname, aval) in sorted_attrs {
                    out.push(format!("| {attr_indent}{aname}=\"{aval}\""));
                }
                if el.namespace == HtmlNamespace::Html && el.tag == "template" {
                    out.push(format!("| {attr_indent}content"));
                    if let Some(frag_id) = doc.template_content(nid) {
                        if let Some(frag) = doc.node(frag_id) {
                            serialize_node_list(doc, &frag.children, depth + 2, None, out);
                        }
                    }
                } else {
                    serialize_node_list(doc, &node.children, depth + 1, None, out);
                }
            }
            NodeKind::Document => {
                serialize_node_list(doc, &node.children, depth, None, out);
            }
        }
        idx += 1;
    }
    if let Some((dt_idx, dt)) = doctype {
        if dt_idx >= children.len() {
            out.push(format_doctype_line(dt));
        }
    }
}

fn serialize_document_for_dat(doc: &Document) -> Vec<String> {
    let mut out = Vec::new();
    if let Some(root) = doc.node(doc.root) {
        let dt = doc.doctype.as_ref().map(|(pos, d)| (*pos, d));
        serialize_node_list(doc, &root.children, 0, dt, &mut out);
    }
    out
}

#[test]
fn html5lib_upstream_tree_construction_conformance() {
    let tree_dir = resolve_tree_dir(&html5lib_oracle_base());
    let mut files: Vec<PathBuf> = fs::read_dir(&tree_dir)
        .unwrap_or_else(|e| panic!("missing tree dir {}: {e}", tree_dir.display()))
        .filter_map(|e| e.ok().map(|x| x.path()))
        .filter(|p| p.extension().and_then(|s| s.to_str()) == Some("dat"))
        .collect();
    files.sort();
    assert_eq!(files.len(), 62, "expected 62 wpt tree-construction .dat files");

    let mut total = 0usize;
    let mut passed = 0usize;
    let mut file_stats: BTreeMap<String, (usize, usize)> = BTreeMap::new();
    let mut sample_fails: Vec<String> = Vec::new();

    for path in &files {
        let fname = path.file_name().unwrap().to_string_lossy().to_string();
        let raw = fs::read_to_string(path).expect("read .dat");
        let cases = parse_dat_file(&fname, &raw);
        for case in cases {
            total += 1;
            let entry = file_stats.entry(case.file.clone()).or_insert((0, 0));
            entry.1 += 1;
            let doc = if let Some(ref frag_ctx) = case.fragment {
                parse_html5_fragment_with_context(&case.data, Some(frag_ctx), case.scripting)
            } else {
                parse_html5_with_scripting(&case.data, case.scripting)
            };
            let got = serialize_document_for_dat(&doc);
            if got == case.expected_doc {
                passed += 1;
                entry.0 += 1;
            } else if sample_fails.len() < 15 {
                sample_fails.push(format!(
                    "{} data={:?}\n  exp={:?}\n  got={:?}",
                    case.file, case.data, case.expected_doc, got
                ));
            }
        }
    }

    assert_eq!(total, 1973, "expected 1973 upstream tree cases");
    println!("HTML5LIB_TREE: {passed} / {total}");
    let mut ranked: Vec<(usize, String, usize, usize)> = file_stats
        .into_iter()
        .map(|(f, (p, t))| (t - p, f, p, t))
        .collect();
    ranked.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    for (fails, fname, p, t) in ranked.iter().take(20) {
        println!("  {fname}: {p} / {t} (fail={fails})");
    }
    for s in &sample_fails {
        println!("  TREE_SAMPLE_FAIL: {s}");
    }
    assert!(
        passed >= 1739,
        "expected >= 1739 / 1973 upstream tree cases, got {passed} / {total}"
    );
}
