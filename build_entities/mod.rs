//! Build-time zero-dependency WHATWG HTML5 named character reference trie compiler.

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::env;
use std::fmt::Write as _;
use std::fs;
use std::path::PathBuf;

struct JsonCursor<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> JsonCursor<'a> {
    fn new(src: &'a str) -> Self {
        Self {
            bytes: src.as_bytes(),
            pos: 0,
        }
    }

    fn skip_ws(&mut self) {
        while self.pos < self.bytes.len() && self.bytes[self.pos].is_ascii_whitespace() {
            self.pos += 1;
        }
    }

    fn peek(&mut self) -> u8 {
        self.skip_ws();
        *self.bytes.get(self.pos).unwrap_or(&0)
    }

    fn expect_byte(&mut self, expected: u8) {
        self.skip_ws();
        let got = *self.bytes.get(self.pos).unwrap_or(&0);
        assert!(
            got == expected,
            "entities.json parse error at {}: expected {}, got {}",
            self.pos,
            expected as char,
            got as char
        );
        self.pos += 1;
    }

    fn parse_hex4(&mut self) -> u16 {
        let mut val: u16 = 0;
        for _ in 0..4 {
            let b = *self.bytes.get(self.pos).expect("truncated \\uXXXX escape");
            self.pos += 1;
            let d = match b {
                b'0'..=b'9' => (b - b'0') as u16,
                b'a'..=b'f' => (b - b'a' + 10) as u16,
                b'A'..=b'F' => (b - b'A' + 10) as u16,
                _ => panic!("invalid hex digit in entities.json at {}", self.pos),
            };
            val = (val << 4) | d;
        }
        val
    }

    fn parse_string(&mut self) -> String {
        self.expect_byte(b'"');
        let mut out = String::new();
        while self.pos < self.bytes.len() {
            let b = self.bytes[self.pos];
            self.pos += 1;
            if b == b'"' {
                return out;
            }
            if b != b'\\' {
                assert!(b < 0x80, "non-ASCII raw byte in entities.json");
                out.push(b as char);
                continue;
            }
            let esc = *self.bytes.get(self.pos).expect("truncated escape");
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
                    if (0xD800..=0xDBFF).contains(&hi) {
                        assert!(
                            self.bytes.get(self.pos..self.pos + 2) == Some(b"\\u"),
                            "unpaired high surrogate in entities.json"
                        );
                        self.pos += 2;
                        let lo = self.parse_hex4() as u32;
                        assert!(
                            (0xDC00..=0xDFFF).contains(&lo),
                            "invalid low surrogate in entities.json"
                        );
                        let cp = 0x10000 + (((hi - 0xD800) << 10) | (lo - 0xDC00));
                        out.push(char::from_u32(cp).expect("invalid surrogate pair"));
                    } else {
                        out.push(char::from_u32(hi).expect("invalid unicode escape"));
                    }
                }
                _ => panic!("unsupported escape \\{} in entities.json", esc as char),
            }
        }
        panic!("unterminated string in entities.json");
    }

    fn parse_u32(&mut self) -> u32 {
        self.skip_ws();
        let start = self.pos;
        let mut val: u32 = 0;
        while self.pos < self.bytes.len() && self.bytes[self.pos].is_ascii_digit() {
            val = val
                .checked_mul(10)
                .and_then(|v| v.checked_add((self.bytes[self.pos] - b'0') as u32))
                .expect("integer overflow in entities.json");
            self.pos += 1;
        }
        assert!(self.pos > start, "expected integer at {}", self.pos);
        val
    }

    fn parse_codepoints_array(&mut self) -> (u32, u32) {
        self.expect_byte(b'[');
        let cp1 = self.parse_u32();
        let cp2 = if self.peek() == b',' {
            self.expect_byte(b',');
            self.parse_u32()
        } else {
            0
        };
        self.expect_byte(b']');
        (cp1, cp2)
    }

    fn parse_entry_obj(&mut self) -> (u32, u32) {
        self.expect_byte(b'{');
        let mut cps: Option<(u32, u32)> = None;
        let mut chars: Option<String> = None;
        if self.peek() != b'}' {
            loop {
                let field = self.parse_string();
                self.expect_byte(b':');
                match field.as_str() {
                    "codepoints" => cps = Some(self.parse_codepoints_array()),
                    "characters" => chars = Some(self.parse_string()),
                    other => panic!("unexpected field {other} in entities.json"),
                }
                if self.peek() == b',' {
                    self.expect_byte(b',');
                } else {
                    break;
                }
            }
        }
        self.expect_byte(b'}');
        let (cp1, cp2) = cps.expect("missing codepoints field");
        let ch_str = chars.expect("missing characters field");
        let mut expected = String::new();
        expected.push(char::from_u32(cp1).expect("invalid cp1"));
        if cp2 != 0 {
            expected.push(char::from_u32(cp2).expect("invalid cp2"));
        }
        assert!(
            ch_str == expected,
            "codepoint/character mismatch for ({cp1}, {cp2})"
        );
        (cp1, cp2)
    }
}

struct TrieNode {
    children: BTreeMap<u8, usize>,
    val_idx: u16,
}

impl TrieNode {
    fn new() -> Self {
        Self {
            children: BTreeMap::new(),
            val_idx: 0,
        }
    }
}

fn format_int_array<T: std::fmt::Display>(
    out: &mut String,
    ty: &str,
    name: &str,
    items: &[T],
    per_line: usize,
) {
    let _ = writeln!(out, "pub(crate) const {name}: &[{ty}] = &[");
    for chunk in items.chunks(per_line) {
        out.push_str("   ");
        for v in chunk {
            let _ = write!(out, " {v},");
        }
        out.push('\n');
    }
    let _ = writeln!(out, "];");
}

pub fn generate_entities_trie() {
    println!("cargo:rerun-if-changed=specs/html/entities.json");
    println!("cargo:rerun-if-changed=build_entities");

    let raw = fs::read_to_string("specs/html/entities.json")
        .expect("failed to read specs/html/entities.json");
    let mut cur = JsonCursor::new(&raw);
    cur.expect_byte(b'{');

    let mut nodes = vec![TrieNode::new()];
    let mut val_map: HashMap<(u32, u32), u16> = HashMap::new();
    let mut cp1_table: Vec<u32> = vec![0];
    let mut cp2_table: Vec<u32> = vec![0];
    let mut entry_count: usize = 0;

    if cur.peek() != b'}' {
        loop {
            let key = cur.parse_string();
            cur.expect_byte(b':');
            let pair = cur.parse_entry_obj();
            let rest = key.strip_prefix('&').expect("entity key must start with &");
            assert!(!rest.is_empty(), "empty entity key");
            let val_idx = *val_map.entry(pair).or_insert_with(|| {
                let idx = cp1_table.len();
                assert!(idx <= 0xFFF, "entity value table overflow");
                cp1_table.push(pair.0);
                cp2_table.push(pair.1);
                idx as u16
            });
            let mut node_idx: usize = 0;
            for &b in rest.as_bytes() {
                assert!(b.is_ascii(), "non-ASCII entity key {key}");
                let next_idx = if let Some(&existing) = nodes[node_idx].children.get(&b) {
                    existing
                } else {
                    let nid = nodes.len();
                    nodes.push(TrieNode::new());
                    nodes[node_idx].children.insert(b, nid);
                    nid
                };
                node_idx = next_idx;
            }
            nodes[node_idx].val_idx = val_idx;
            entry_count += 1;
            if cur.peek() == b',' {
                cur.expect_byte(b',');
            } else {
                break;
            }
        }
    }
    cur.expect_byte(b'}');
    assert_eq!(entry_count, 2231, "expected 2231 WHATWG entities");

    let mut bfs_packed: Vec<u32> = vec![nodes[0].val_idx as u32];
    let mut bfs_bytes: Vec<u8> = vec![0];
    let mut queue: VecDeque<(usize, usize)> = VecDeque::new();
    queue.push_back((0, 0));

    while let Some((orig_id, bfs_id)) = queue.pop_front() {
        let child_start = bfs_packed.len();
        let child_len = nodes[orig_id].children.len();
        assert!(child_start <= 0x3FFF, "trie node index exceeds 14 bits");
        assert!(child_len <= 0x3F, "trie fanout exceeds 6 bits");
        let val_idx = bfs_packed[bfs_id] & 0xFFF;
        bfs_packed[bfs_id] =
            ((child_start as u32) << 18) | ((child_len as u32) << 12) | val_idx;
        for (&edge_b, &orig_child) in &nodes[orig_id].children {
            let new_child = bfs_packed.len();
            bfs_packed.push(nodes[orig_child].val_idx as u32);
            bfs_bytes.push(edge_b);
            queue.push_back((orig_child, new_child));
        }
    }

    let mut out = String::with_capacity(128 * 1024);
    let _ = writeln!(out, "// Generated by build_entities/mod.rs; do not edit.\n");
    let _ = writeln!(out, "pub(crate) const ENTITY_COUNT: usize = {entry_count};");
    format_int_array(&mut out, "u32", "ENTITY_TRIE_NODES", &bfs_packed, 8);
    format_int_array(&mut out, "u8", "ENTITY_TRIE_BYTES", &bfs_bytes, 16);
    format_int_array(&mut out, "u32", "ENTITY_CP1", &cp1_table, 10);
    format_int_array(&mut out, "u32", "ENTITY_CP2", &cp2_table, 10);

    let out_dir = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR unset"));
    let out_path = out_dir.join("html5_entities_gen.rs");
    if fs::read_to_string(&out_path).ok().as_deref() != Some(out.as_str()) {
        fs::write(&out_path, out)
            .unwrap_or_else(|e| panic!("failed to write {}: {e}", out_path.display()));
    }
}
