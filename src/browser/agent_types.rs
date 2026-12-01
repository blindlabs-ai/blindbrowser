//! Agentic semantic action tree types, reports, and state hashing helpers.

use crate::html_dom::{Document, ElementData, NodeId, NodeKind, SanitizeStats};
use crate::sha256::{hex_encode, sha256};
use crate::zero_js_ast::JsTrap;

pub type EffectEpoch = [u64; 6];

pub mod effect_lane {
    pub const NET: usize = 0;
    pub const DOM: usize = 1;
    pub const CSS: usize = 2;
    pub const ESM: usize = 3;
    pub const LAYOUT: usize = 4;
    pub const PAINT: usize = 5;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AgentRole {
    Button,
    Input,
    Link,
    Heading,
    Text,
}

impl AgentRole {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Button => "BUTTON",
            Self::Input => "INPUT",
            Self::Link => "LINK",
            Self::Heading => "HEADING",
            Self::Text => "TEXT",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AgentNode {
    pub action_id: u32,
    pub node_id: NodeId,
    pub role: AgentRole,
    pub dom_id: String,
    pub label: String,
    pub value: String,
    pub bounds: (u32, u32, u32, u32),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AgentSnapshot {
    pub url: String,
    pub epoch: u64,
    pub nodes: Vec<AgentNode>,
    pub state_sha256: [u8; 32],
}

impl AgentSnapshot {
    pub fn state_sha256_hex(&self) -> String {
        hex_encode(&self.state_sha256)
    }

    pub fn format_compact_prompt(&self) -> String {
        let hex = self.state_sha256_hex();
        let short_hex = hex.get(..16).unwrap_or(&hex);
        let mut out = format!("URL: {} | EPOCH: {} | SHA256: {}\n", self.url, self.epoch, short_hex);
        for n in &self.nodes {
            let id_tag = if n.dom_id.is_empty() { String::new() } else { format!(" #{}", n.dom_id) };
            let val_tag = if n.role == AgentRole::Input {
                format!(" val=\"{}\"", n.value)
            } else {
                String::new()
            };
            let (x, y, w, h) = n.bounds;
            out.push_str(&format!(
                "[{}] {}{} \"{}\"{} @({},{},{},{})\n",
                n.action_id, n.role.label(), id_tag, n.label, val_tag, x, y, w, h
            ));
        }
        out
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AgentAction {
    Click(u32),
    Type { target: u32, text: String },
    ClickXY(u32, u32),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BrowserError {
    UnknownAction(u32),
    HitMiss { x: u32, y: u32 },
    TargetNotInput(u32),
    ScriptTrap(JsTrap),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PageLoadReport {
    pub url: String,
    pub epoch: u64,
    pub sanitize: SanitizeStats,
    pub scripts_executed: usize,
    pub fuel_used: u64,
    pub blocked_traps: Vec<JsTrap>,
    pub egress_attempts: Vec<String>,
    pub console_logs: Vec<String>,
    pub paint_cmd_count: usize,
    pub agent_node_count: usize,
    pub state_sha256: [u8; 32],
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ActionReceipt {
    pub epoch: u64,
    pub target_node: NodeId,
    pub handlers_fired: usize,
    pub console_logs: Vec<String>,
    pub blocked_traps: Vec<JsTrap>,
    pub egress_attempts: Vec<String>,
    pub state_sha256: [u8; 32],
}

#[repr(C, align(64))]
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct EventLoopTick {
    pub next_timer_ms: Option<u64>,
    pub tasks_ran: usize,
    pub timers_pending: usize,
    pub microtasks_run: usize,
    pub raf_run: usize,
    pub mutations_delivered: usize,
    pub intersections_delivered: usize,
    pub resizes_delivered: usize,
    pub custom_element_reactions: usize,
    pub dirty_rect_x: i32,
    pub dirty_rect_y: i32,
    pub dirty_rect_w: i32,
    pub dirty_rect_h: i32,
    pub dom_dirty: bool,
}

impl EventLoopTick {
    /// Returns the document-space dirty bounding box `[x, y, w, h]` when bounded.
    pub fn dirty_rect(&self) -> Option<[i32; 4]> {
        (self.dirty_rect_w > 0 && self.dirty_rect_h > 0).then_some([
            self.dirty_rect_x,
            self.dirty_rect_y,
            self.dirty_rect_w,
            self.dirty_rect_h,
        ])
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScriptFault {
    pub script_index: usize,
    pub src: String,
    pub error: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PendingFetchReq {
    pub id: u64,
    pub url: String,
    pub method: String,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PendingScriptChunk {
    pub id: u64,
    pub url: String,
    pub elem_id: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MediaChunk {
    pub track_id: u32,
    pub mime: String,
    pub bytes: Vec<u8>,
    pub timestamp_offset_ms: i64,
    pub end_of_stream: bool,
}

pub(crate) fn classify_agent_role(doc: &Document, id: NodeId, el: &ElementData) -> Option<AgentRole> {
    match el.tag.as_str() {
        "button" => Some(AgentRole::Button),
        "input" => {
            let ty = doc.get_attr(id, "type").unwrap_or("text").to_ascii_lowercase();
            if ty == "submit" || ty == "button" { Some(AgentRole::Button) } else { Some(AgentRole::Input) }
        }
        "textarea" | "select" => Some(AgentRole::Input),
        "a" => Some(AgentRole::Link),
        "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => Some(AgentRole::Heading),
        _ => {
            let has_direct_text = doc.node(id).is_some_and(|n| {
                n.children.iter().any(|&cid| {
                    matches!(doc.node(cid).map(|c| &c.kind), Some(NodeKind::Text(t)) if !t.trim().is_empty())
                })
            });
            has_direct_text.then_some(AgentRole::Text)
        }
    }
}

pub(crate) fn compute_label(doc: &Document, id: NodeId, el: &ElementData) -> String {
    let txt = doc.text_content(id);
    let trimmed = txt.trim();
    if !trimmed.is_empty() {
        return trimmed.to_string();
    }
    if let Some(aria) = doc.get_attr(id, "aria-label").filter(|s| !s.trim().is_empty()) {
        return aria.trim().to_string();
    }
    if let Some(ph) = doc.get_attr(id, "placeholder").filter(|s| !s.trim().is_empty()) {
        return ph.trim().to_string();
    }
    if !el.id.is_empty() { el.id.clone() } else { el.tag.clone() }
}

pub(crate) fn hash_tab_state(
    url: &str,
    epoch: u64,
    doc: &Document,
    logs: &[String],
    traps: &[JsTrap],
) -> [u8; 32] {
    let mut buf = Vec::with_capacity(512);
    buf.extend_from_slice(url.as_bytes());
    buf.extend_from_slice(&epoch.to_le_bytes());
    for node in &doc.nodes {
        buf.extend_from_slice(&(node.id as u64).to_le_bytes());
        match &node.kind {
            NodeKind::Document => buf.push(0),
            NodeKind::Comment(c) => {
                buf.push(5);
                buf.extend_from_slice(c.as_bytes());
            }
            NodeKind::Text(t) => {
                buf.push(1);
                buf.extend_from_slice(t.as_bytes());
            }
            NodeKind::Element(el) => {
                buf.push(2);
                buf.extend_from_slice(el.tag.as_bytes());
                buf.push(b'|');
                buf.extend_from_slice(el.id.as_bytes());
                buf.push(b'|');
                buf.extend_from_slice(el.value.as_bytes());
                buf.push(b'|');
                buf.extend_from_slice(el.inline_style.as_bytes());
            }
        }
    }
    for log in logs {
        buf.push(3);
        buf.extend_from_slice(log.as_bytes());
    }
    for trap in traps {
        buf.push(4);
        buf.extend_from_slice(format!("{trap:?}").as_bytes());
    }
    sha256(&buf)
}
