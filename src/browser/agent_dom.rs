//! Naturally agentic BrowserTab with ZeroJS execution and CoW speculative forking.

pub use crate::agent_types::{
    effect_lane, ActionReceipt, AgentAction, AgentNode, AgentRole, AgentSnapshot, BrowserError,
    EffectEpoch, EventLoopTick, MediaChunk, PageLoadReport, PendingFetchReq, PendingScriptChunk,
    ScriptFault,
};
use crate::agent_types::{classify_agent_role, compute_label, hash_tab_state};
use crate::browser::module_loader::{
    build_html_script_plan, extract_module_specifiers, is_url_like_specifier, ImportMap,
    ModuleGraphState, RootModuleEntry,
};
use crate::constants::codec_util::{decode_base64_bounded, decode_percent_bounded};
use crate::constants::dom_css::DATA_JS_MIME_TYPES;
use crate::constants::vm_sentinels::{
    KEY_ASYNC_FETCH_FLAG, KEY_COOP_LOOP_FLAG, MAX_DATA_JS_BYTES, MAX_DYNAMIC_SCRIPT_CHUNKS,
    MAX_MICROTASK_DRAIN,
};
use crate::css_cascade::{CssRuleV2, MediaEnv, RuleIndex, StyleV2};
use crate::css_grid_table::css_stack::collect_doc_style_nodes;
use crate::css_grid_table::layout_document_v2_with_rules;
use crate::css_layout::{LayoutScene, PaintCmd, RectU32};
use crate::css_measure::parse_doc_rules_and_index;
use crate::css_props::parse_color;
use crate::css_text::text_width_px_styled;
use crate::html5_forms::form_submit_url as build_form_submit_url;
use crate::html5_tree::parse_html5;
use crate::html_dom::{
    composed_event_path, find_inline_decl_span, Document, DomEvent, ElementData,
    EventDispatchResult, MutationObserverInit, NodeId, NodeKind, ObserverId, ScriptTag,
};
use crate::nanbox::{HostBuiltin, JsWord};
use crate::reg_intrinsics::reg_webapi;
use crate::reg_intrinsics_std::check_url_hygiene;
use crate::reg_vm::{is_catchable, FetchHook, RegVm};
use crate::zero_js_ast::JsTrap;
use crate::zero_js_dom::{check_egress_url, url_has_path_smuggling, JsPolicy, JsVal};
use std::cell::Cell;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::time::Instant;

const STAGE_ESM: usize = 0;
const STAGE_STYLE: usize = 1;
const STAGE_LAYOUT: usize = 2;
const STAGE_OBSERVERS: usize = 3;
const STAGE_PAINT: usize = 4;

const fn stage_read_mask(stage: usize) -> u8 {
    match stage {
        STAGE_ESM => (1u8 << effect_lane::ESM) | (1u8 << effect_lane::NET),
        STAGE_STYLE | STAGE_LAYOUT => (1u8 << effect_lane::DOM) | (1u8 << effect_lane::CSS),
        STAGE_OBSERVERS => 1u8 << effect_lane::LAYOUT,
        STAGE_PAINT => {
            (1u8 << effect_lane::CSS) | (1u8 << effect_lane::LAYOUT) | (1u8 << effect_lane::NET)
        }
        _ => 0,
    }
}

fn stage_row_dirty(seen: &[u64; 6], epoch: &[u64; 6], mask: u8) -> bool {
    let mut dirty = false;
    for lane in 0..6 {
        if (mask & (1u8 << lane)) != 0 && seen[lane] != epoch[lane] {
            dirty = true;
        }
    }
    dirty
}

fn sync_stage_row_seen(seen: &mut [u64; 6], epoch: &[u64; 6], mask: u8) {
    for lane in 0..6 {
        if (mask & (1u8 << lane)) != 0 {
            seen[lane] = epoch[lane];
        }
    }
}

fn has_uri_scheme(s: &str) -> bool {
    let bytes = s.as_bytes();
    let Some(&first) = bytes.first() else {
        return false;
    };
    if !first.is_ascii_alphabetic() {
        return false;
    }
    for &b in bytes.get(1..).unwrap_or(&[]) {
        if b == b':' {
            return true;
        }
        if !(b.is_ascii_alphanumeric() || matches!(b, b'+' | b'-' | b'.')) {
            return false;
        }
    }
    false
}

fn collapse_single_dot_path(path: &str) -> String {
    let mut parts: Vec<&str> = Vec::new();
    let mut iter = path.split('/').peekable();
    while let Some(seg) = iter.next() {
        let is_last = iter.peek().is_none();
        if seg == "." {
            if is_last && !parts.is_empty() {
                parts.push("");
            }
        } else {
            parts.push(seg);
        }
    }
    if parts.is_empty() || (parts.len() == 1 && parts.first().copied() == Some("")) {
        "/".to_string()
    } else {
        parts.join("/")
    }
}

fn normalize_http_url_dots(url: &str) -> String {
    let Some(scheme_pos) = url.find("://") else {
        return url.to_string();
    };
    let after_scheme_idx = scheme_pos.saturating_add(3);
    let after_scheme = url.get(after_scheme_idx..).unwrap_or("");
    let auth_len = after_scheme.find(['/', '?', '#']).unwrap_or(after_scheme.len());
    let head = url.get(..after_scheme_idx.saturating_add(auth_len)).unwrap_or(url);
    let tail = after_scheme.get(auth_len..).unwrap_or("");
    if tail.is_empty() || tail.starts_with('?') || tail.starts_with('#') {
        return url.to_string();
    }
    let suffix_pos = tail.find(['?', '#']).unwrap_or(tail.len());
    let path = tail.get(..suffix_pos).unwrap_or(tail);
    let suffix = tail.get(suffix_pos..).unwrap_or("");
    let norm_path = collapse_single_dot_path(path);
    format!("{head}{norm_path}{suffix}")
}

/// Resolve an external `<script src>` against a document base URL per RFC 3986
/// while preserving non-HTTP(S) schemes (`data:`, `javascript:`, etc.) and `..`
/// segments (for downstream path-smuggling security checks) and normalizing `.` segments.
pub fn resolve_script_url(base: &str, raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return base.trim().to_string();
    }
    if trimmed.starts_with("//") {
        let base_low = base.trim().to_ascii_lowercase();
        let scheme = if base_low.starts_with("http://") { "http:" } else { "https:" };
        return normalize_http_url_dots(&format!("{scheme}{trimmed}"));
    }
    if has_uri_scheme(trimmed) {
        let low = trimmed.to_ascii_lowercase();
        if low.starts_with("http://") || low.starts_with("https://") {
            return normalize_http_url_dots(trimmed);
        }
        return trimmed.to_string();
    }
    let base_t = base.trim();
    let Some(scheme_pos) = base_t.find("://") else {
        return trimmed.to_string();
    };
    let after_idx = scheme_pos.saturating_add(3);
    let after = base_t.get(after_idx..).unwrap_or("");
    let auth_len = after.find(['/', '?', '#']).unwrap_or(after.len());
    let origin = base_t.get(..after_idx.saturating_add(auth_len)).unwrap_or(base_t);
    if trimmed.starts_with('/') {
        return normalize_http_url_dots(&format!("{origin}{trimmed}"));
    }
    if trimmed.starts_with('?') || trimmed.starts_with('#') {
        let base_no_frag = base_t.split('#').next().unwrap_or(base_t);
        let base_path_part = if trimmed.starts_with('?') {
            base_no_frag.split('?').next().unwrap_or(base_no_frag)
        } else {
            base_no_frag
        };
        return format!("{base_path_part}{trimmed}");
    }
    let rest = after.get(auth_len..).unwrap_or("/");
    let path_only = rest.split(['?', '#']).next().unwrap_or("/");
    let dir = match path_only.rfind('/') {
        Some(pos) => path_only.get(..=pos).unwrap_or("/"),
        None => "/",
    };
    normalize_http_url_dots(&format!("{origin}{dir}{trimmed}"))
}

/// Decode an in-memory RFC 2397 `data:` JavaScript URI with zero network egress.
/// Returns `Ok(None)` for non-`data:` URLs, `Ok(Some(js))` for allowed JS MIME types,
/// and `Err(JsTrap::EgressBlocked(_))` for non-JS/HTML/SVG/oversized/malformed `data:` URIs.
pub fn decode_data_js_url(raw: &str) -> Result<Option<String>, JsTrap> {
    let trimmed = raw.trim();
    if !trimmed.get(..5).is_some_and(|p| p.eq_ignore_ascii_case("data:")) {
        return Ok(None);
    }
    let rest = trimmed.get(5..).unwrap_or("");
    let Some((meta, payload)) = rest.split_once(',') else {
        return Err(JsTrap::EgressBlocked("scheme_denied:data_malformed".to_string()));
    };
    if payload.len() > MAX_DATA_JS_BYTES.saturating_mul(2) {
        return Err(JsTrap::EgressBlocked("data_body_exceeded".to_string()));
    }
    let mut parts = meta.split(';');
    let mime = parts.next().unwrap_or("").trim().to_ascii_lowercase();
    let is_js_mime = DATA_JS_MIME_TYPES.contains(&mime.as_str());
    if !is_js_mime {
        return Err(JsTrap::EgressBlocked(format!("scheme_denied:data:{mime}")));
    }
    let mut is_base64 = false;
    for raw_tok in parts {
        let tok = raw_tok.trim();
        if tok.is_empty() {
            continue;
        }
        if tok.eq_ignore_ascii_case("base64") {
            is_base64 = true;
        } else if tok.get(..8).is_some_and(|p| p.eq_ignore_ascii_case("charset=")) {
            let cs = tok.get(8..).unwrap_or("").trim().trim_matches('"').trim_matches('\'');
            if !(cs.eq_ignore_ascii_case("utf-8")
                || cs.eq_ignore_ascii_case("utf8")
                || cs.eq_ignore_ascii_case("us-ascii")
                || cs.eq_ignore_ascii_case("ascii")
                || cs.eq_ignore_ascii_case("iso-8859-1"))
            {
                return Err(JsTrap::EgressBlocked("scheme_denied:data_charset".to_string()));
            }
        } else {
            return Err(JsTrap::EgressBlocked("scheme_denied:data_param".to_string()));
        }
    }
    let raw_bytes = if is_base64 {
        decode_base64_bounded(payload, MAX_DATA_JS_BYTES)?
    } else {
        decode_percent_bounded(payload, MAX_DATA_JS_BYTES)?
    };
    let text = String::from_utf8(raw_bytes)
        .map_err(|_| JsTrap::EgressBlocked("data_invalid_utf8".to_string()))?;
    Ok(Some(text))
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum ModuleRecordState {
    Unlinked,
    Fetching,
    Linked,
    Evaluated,
    Failed,
}

impl ModuleRecordState {
    fn as_str(self) -> &'static str {
        ["unlinked", "fetching", "linked", "evaluated", "failed"][self as usize]
    }

    fn can_advance_to(self, next: Self) -> bool {
        match (self, next) {
            (a, b) if a == b => true,
            (Self::Evaluated | Self::Failed, _) => false,
            (_, Self::Failed) => true,
            (Self::Unlinked, Self::Fetching | Self::Linked | Self::Evaluated) => true,
            (Self::Fetching, Self::Linked | Self::Evaluated) => true,
            (Self::Linked, Self::Evaluated) => true,
            _ => false,
        }
    }
}

#[derive(Clone, Debug)]
struct ModuleRecord {
    base_url: String,
    state: ModuleRecordState,
    deps: Vec<String>,
    pending_promises: Vec<u32>,
}

#[derive(Clone, Debug)]
struct CachedStylesheet {
    key_hash: u64,
    viewport_w: u32,
    viewport_h: u32,
    dark_mode: bool,
    style_gen: u64,
    adopted_style_gen: u64,
    rules: Vec<CssRuleV2>,
    index: RuleIndex,
}

fn fnv1a_extend(mut h: u64, bytes: &[u8]) -> u64 {
    for b in bytes.iter().copied() {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x1000_0000_01b3);
    }
    h ^ 0xff
}

fn union_dirty_rect(acc: &mut Option<[i32; 4]>, r: [i32; 4]) {
    if r[2] <= 0 || r[3] <= 0 {
        return;
    }
    match acc {
        None => *acc = Some(r),
        Some(cur) => {
            let x0 = cur[0].min(r[0]);
            let y0 = cur[1].min(r[1]);
            let x1 = cur[0].saturating_add(cur[2]).max(r[0].saturating_add(r[2]));
            let y1 = cur[1].saturating_add(cur[3]).max(r[1].saturating_add(r[3]));
            *cur = [x0, y0, x1.saturating_sub(x0), y1.saturating_sub(y0)];
        }
    }
}

#[derive(Clone, Debug)]
pub struct BrowserTab {
    url: String,
    epoch: u64,
    viewport_w: u32,
    viewport_h: u32,
    stylesheet: String,
    doc: Document,
    vm: RegVm,
    layout: LayoutScene,
    cached_css: Option<CachedStylesheet>,
    layout_styles: Vec<StyleV2>,
    node_to_paint_cmd: Vec<Vec<usize>>,
    inline_color_mask: Vec<u8>,
    last_layout_dirty_gen: u64,
    last_layout_gen: u64,
    last_paint_gen: u64,
    last_dirty_rect: Option<[i32; 4]>,
    tick_full_relayout: bool,
    mutation_callbacks: BTreeMap<ObserverId, JsWord>,
    fixtures: BTreeMap<String, String>,
    fetch_hook: Option<FetchHook>,
    script_loader: Option<FetchHook>,
    max_data_scripts: Option<usize>,
    async_fetch_enabled: bool,
    cooperative_event_loop: bool,
    prefers_dark: bool,
    host_env: crate::host_env::HostEnv,
    effect_epoch: EffectEpoch,
    stage_last_seen: [EffectEpoch; 5],
    stage_run_counts: [u64; 5],
    last_synced_dom_gen: u64,
    last_synced_style_gen: u64,
    last_synced_adopted_gen: u64,
    last_synced_layout_gen: u64,
    last_synced_paint_gen: u64,
    last_img_scan_dirty_gen: u64,
    seen_image_urls: HashSet<String>,
    module_graph: ModuleGraphState,
    module_records: BTreeMap<String, ModuleRecord>,
    preseeded_modules: BTreeMap<String, String>,
    seen_importmap_nodes: HashSet<NodeId>,
    seen_stylesheet_links: HashSet<NodeId>,
    bare_module_aliases: Vec<(String, String)>,
    module_scripts_executed: usize,
    timer_due_ms: BTreeMap<u64, u64>,
    last_tick_now_ms: u64,
    dom_content_loaded_fired: bool,
    window_load_fired: bool,
    pending_script_waiters: BTreeMap<u64, (NodeId, String)>,
    hydration_faults: Vec<String>,
    load_page_faults: Vec<ScriptFault>,
    state_sha256: Cell<[u8; 32]>,
    state_hash_dirty: Cell<bool>,
}

impl BrowserTab {
    pub fn new(viewport_w: u32, viewport_h: u32) -> Self {
        let mut doc = Document::empty();
        doc.allow_dynamic_style = true;
        doc.allow_airlocked_script_src = true;
        let vm = RegVm::new(JsPolicy::default());
        let mut tab = Self {
            url: "about:blank".to_string(),
            epoch: 0,
            viewport_w,
            viewport_h,
            stylesheet: String::new(),
            doc,
            vm,
            layout: LayoutScene {
                viewport_w,
                viewport_h,
                content_h: viewport_h,
                paint_cmds: Vec::new(),
                hit_regions: Vec::new(),
                clip_bounds: Vec::new(),
            },
            cached_css: None,
            layout_styles: Vec::new(),
            node_to_paint_cmd: Vec::new(),
            inline_color_mask: Vec::new(),
            last_layout_dirty_gen: 0,
            last_layout_gen: 0,
            last_paint_gen: 0,
            last_dirty_rect: None,
            tick_full_relayout: false,
            mutation_callbacks: BTreeMap::new(),
            fixtures: BTreeMap::new(),
            fetch_hook: None,
            script_loader: None,
            max_data_scripts: None,
            async_fetch_enabled: false,
            cooperative_event_loop: false,
            prefers_dark: false,
            host_env: crate::host_env::HostEnv::detect(),
            effect_epoch: [0; 6],
            stage_last_seen: [[0; 6]; 5],
            stage_run_counts: [0; 5],
            last_synced_dom_gen: 0,
            last_synced_style_gen: 0,
            last_synced_adopted_gen: 0,
            last_synced_layout_gen: 0,
            last_synced_paint_gen: 0,
            last_img_scan_dirty_gen: 0,
            seen_image_urls: HashSet::new(),
            module_graph: ModuleGraphState::default(),
            module_records: BTreeMap::new(),
            preseeded_modules: BTreeMap::new(),
            seen_importmap_nodes: HashSet::new(),
            seen_stylesheet_links: HashSet::new(),
            bare_module_aliases: Vec::new(),
            module_scripts_executed: 0,
            timer_due_ms: BTreeMap::new(),
            last_tick_now_ms: 0,
            dom_content_loaded_fired: false,
            window_load_fired: false,
            pending_script_waiters: BTreeMap::new(),
            hydration_faults: Vec::new(),
            load_page_faults: Vec::new(),
            state_sha256: Cell::new([0u8; 32]),
            state_hash_dirty: Cell::new(true),
        };
        tab.sync_vm_runtime_flags();
        tab.relayout();
        tab.invalidate_state_hash();
        tab
    }

    fn sync_vm_runtime_flags(&mut self) {
        self.vm.viewport_w = self.viewport_w.max(1);
        self.vm.viewport_h = self.viewport_h.max(1);
        self.vm.set_host_env(self.host_env.clone());
        let vp_sym = self.vm.syms.intern(reg_webapi::KEY_MEDIA_VIEWPORT_READY);
        self.vm.globals.insert(vp_sym, JsWord::TRUE);
        let dark_sym = self.vm.syms.intern(reg_webapi::KEY_PREFERS_DARK);
        if self.prefers_dark {
            self.vm.globals.insert(dark_sym, JsWord::TRUE);
        } else {
            self.vm.globals.remove(&dark_sym);
        }
        let async_sym = self.vm.syms.intern(KEY_ASYNC_FETCH_FLAG);
        if self.async_fetch_enabled {
            self.vm.globals.insert(async_sym, JsWord::TRUE);
        } else {
            self.vm.globals.remove(&async_sym);
        }
        let coop_sym = self.vm.syms.intern(KEY_COOP_LOOP_FLAG);
        if self.cooperative_event_loop {
            self.vm.globals.insert(coop_sym, JsWord::TRUE);
        } else {
            self.vm.globals.remove(&coop_sym);
        }
    }

    pub fn prefers_dark(&self) -> bool {
        self.prefers_dark
    }

    pub fn set_prefers_dark(&mut self, dark: bool) {
        if self.prefers_dark == dark {
            return;
        }
        self.prefers_dark = dark;
        self.cached_css = None;
        self.sync_vm_runtime_flags();
        self.refresh_media_queries_and_layout();
    }

    pub fn host_env(&self) -> &crate::host_env::HostEnv {
        self.vm.host_env()
    }

    pub fn set_host_env(&mut self, env: crate::host_env::HostEnv) {
        self.host_env = env.clone();
        self.vm.set_host_env(env);
    }

    pub fn set_viewport_metrics(&mut self, dpr: f64, scroll_x: f64, scroll_y: f64) {
        self.vm.set_viewport_metrics(dpr, scroll_x, scroll_y);
        self.host_env = self.vm.host_env().clone();
    }

    pub fn effect_epoch(&self) -> EffectEpoch {
        self.effect_epoch
    }

    pub fn stage_run_counts(&self) -> [u64; 5] {
        self.stage_run_counts
    }

    pub fn stage_last_seen(&self) -> &[EffectEpoch; 5] {
        &self.stage_last_seen
    }

    pub fn module_scripts_executed(&self) -> usize {
        self.module_scripts_executed
    }

    pub fn module_record_state(&self, url: &str) -> Option<&'static str> {
        let resolved = self.module_graph.resolve_specifier(url, &self.url);
        self.module_records
            .get(&resolved)
            .or_else(|| self.module_records.get(url))
            .map(|rec| rec.state.as_str())
    }

    pub fn set_async_fetch_enabled(&mut self, enabled: bool) {
        self.async_fetch_enabled = enabled;
        self.sync_vm_runtime_flags();
    }

    pub fn set_cooperative_event_loop(&mut self, enabled: bool) {
        self.cooperative_event_loop = enabled;
        self.sync_vm_runtime_flags();
    }

    pub fn hydration_faults(&self) -> &[String] {
        &self.hydration_faults
    }

    pub fn load_page_faults(&self) -> &[ScriptFault] {
        &self.load_page_faults
    }

    fn record_script_fault(&mut self, script_index: usize, src: &str, error: String) {
        self.hydration_faults
            .push(format!("script_fault[{script_index}]:{src}:{error}"));
        self.load_page_faults.push(ScriptFault {
            script_index,
            src: src.to_string(),
            error,
        });
    }

    fn eval_page_script_checked(
        &mut self,
        script_index: usize,
        src_label: &str,
        source: &str,
    ) -> Result<(), JsTrap> {
        let max_bytes = self.vm.policy().max_script_bytes;
        if source.len() > max_bytes {
            let trap = JsTrap::RuntimeError(format!(
                "script_bytes_exceeded:{}>{max_bytes}",
                source.len()
            ));
            let err = format!("{trap:?}");
            self.vm.blocked_traps.push(trap.clone());
            self.record_script_fault(script_index, src_label, err);
            return Err(trap);
        }
        match self.vm.eval_ts_with_doc(source, Some(&mut self.doc)) {
            Ok(_) => Ok(()),
            Err(trap) => {
                if self.vm.blocked_traps.last() != Some(&trap) {
                    self.vm.blocked_traps.push(trap.clone());
                }
                self.record_script_fault(script_index, src_label, format!("{trap:?}"));
                Err(trap)
            }
        }
    }

    pub fn take_pending_fetches(&mut self) -> Vec<PendingFetchReq> {
        reg_webapi::take_pending_fetches_vm(&mut self.vm)
    }

    pub fn resolve_fetch(
        &mut self,
        id: u64,
        status: u16,
        headers: Vec<(String, String)>,
        body: Vec<u8>,
    ) {
        self.vm.fuel_limit = self.vm.fuel_used.saturating_add(self.vm.policy.max_fuel);
        if let Err(trap) = reg_webapi::resolve_fetch_vm(
            &mut self.vm,
            id,
            status,
            headers,
            body,
            Some(&mut self.doc),
        ) {
            self.hydration_faults.push(format!("resolve_fetch_trap:{id}:{trap:?}"));
            self.vm.blocked_traps.push(trap);
        } else if let Err(trap) = self.step_turn() {
            self.hydration_faults.push(format!("resolve_fetch_microtask_trap:{id}:{trap:?}"));
            self.vm.microtasks.clear();
            self.vm.blocked_traps.push(trap);
        }
        self.finish_dom_mutation();
    }

    pub fn take_media_append_chunks(&mut self) -> Vec<MediaChunk> {
        reg_webapi::take_media_chunks_vm(&mut self.vm)
    }

    fn gate_external_script_url(&mut self, raw_url: &str, resolved: &str) -> Result<String, JsTrap> {
        self.vm.egress_attempts.push(resolved.to_string());
        if url_has_path_smuggling(raw_url) || url_has_path_smuggling(resolved) {
            return Err(JsTrap::EgressBlocked(format!("path_smuggling:{raw_url}")));
        }
        if raw_url.to_ascii_lowercase().contains("tok_")
            || resolved.to_ascii_lowercase().contains("tok_")
        {
            return Err(JsTrap::EgressBlocked(format!("secret_prefix:{raw_url}")));
        }
        let canon = crate::webapi::webapi_url::canonicalize_http_url(resolved)
            .unwrap_or_else(|| resolved.to_string());
        check_url_hygiene(&canon).and_then(|clean| {
            if !self.vm.policy().net.allowed_hosts.is_empty() {
                check_egress_url(&clean, &self.vm.policy().net)
            } else {
                Ok(clean)
            }
        })
    }

    pub fn take_pending_script_chunks(&mut self) -> Vec<PendingScriptChunk> {
        let raw = self.doc.take_pending_script_chunks_raw();
        let mut out = Vec::with_capacity(raw.len());
        for (id, raw_src, elem_id) in raw {
            let resolved = resolve_script_url(&self.url, &raw_src);
            self.pending_script_waiters
                .insert(id, (elem_id, resolved.clone()));
            out.push(PendingScriptChunk {
                id,
                url: resolved,
                elem_id,
            });
        }
        out
    }

    fn make_dom_event_word(&mut self, event_name: &str, target: JsWord) -> JsWord {
        match self.vm.alloc_obj(None) {
            Ok(ev) => {
                let ev_str = self.vm.alloc_str(event_name.to_string());
                let _ = self.vm.set_obj_prop_name(ev, "type", ev_str);
                let _ = self.vm.set_obj_prop_name(ev, "target", target);
                let _ = self.vm.set_obj_prop_name(ev, "currentTarget", target);
                ev
            }
            Err(_) => target,
        }
    }

    fn drain_microtasks_or_record(&mut self, fault_prefix: &str, tick: &mut EventLoopTick) {
        if let Err(trap) = self.drain_microtasks_counted(tick) {
            self.hydration_faults.push(format!("{fault_prefix}:{trap:?}"));
            self.vm.microtasks.clear();
            self.vm.blocked_traps.push(trap);
        }
    }

    fn invoke_event_callbacks(
        &mut self,
        cbs: Vec<JsWord>,
        this_word: JsWord,
        ev: JsWord,
        fault_prefix: &str,
        mut tick: Option<&mut EventLoopTick>,
    ) {
        for h in cbs {
            if let Some(fn_w) = Self::resolve_listener_fn(&mut self.vm, h) {
                if fn_w.as_func_id().is_some() || fn_w.as_nat_id().is_some() {
                    if let Some(t) = tick.as_deref_mut() {
                        t.tasks_ran = t.tasks_ran.saturating_add(1);
                    }
                    self.vm.fuel_limit = self.vm.fuel_used.saturating_add(self.vm.policy.max_fuel);
                    if let Err(trap) = self.vm.call_word(fn_w, this_word, &[ev], Some(&mut self.doc)) {
                        self.hydration_faults.push(format!("{fault_prefix}:{trap:?}"));
                        self.vm.blocked_traps.push(trap);
                    }
                }
            }
        }
    }

    fn fire_target_event_with_prop(
        &mut self,
        node_id: usize,
        event_name: &str,
        target_word: JsWord,
        prop_name: Option<&str>,
        elem_expando_id: Option<u32>,
        fault_tag: &str,
        mut tick: Option<&mut EventLoopTick>,
    ) {
        let ev_lower = event_name.to_ascii_lowercase();
        let mut cbs: Vec<JsWord> = self
            .vm
            .listeners
            .iter()
            .filter(|b| b.node_id == node_id && b.event == ev_lower)
            .map(|b| b.handler)
            .collect();
        if let Some(pname) = prop_name {
            let sym = self.vm.syms.intern(pname);
            let prop_val = match elem_expando_id {
                Some(eid) => self.vm.get_elem_expando(eid, sym),
                None => self.vm.globals.get(&sym).copied(),
            };
            if let Some(h) = prop_val {
                if !h.is_nullish() && !cbs.contains(&h) {
                    cbs.push(h);
                }
            }
        }
        let had_cbs = !cbs.is_empty();
        if had_cbs {
            let ev = self.make_dom_event_word(event_name, target_word);
            self.invoke_event_callbacks(
                cbs,
                target_word,
                ev,
                &format!("{fault_tag}_trap"),
                tick.as_deref_mut(),
            );
        }
        if let Some(t) = tick {
            if had_cbs {
                self.drain_microtasks_or_record(&format!("{fault_tag}_microtask_trap"), t);
            }
        } else {
            let mut dummy = EventLoopTick::default();
            self.drain_microtasks_or_record(&format!("{fault_tag}_microtask_trap"), &mut dummy);
        }
    }

    fn fire_script_chunk_event(&mut self, elem_id: NodeId, event_name: &str) {
        let elem = JsWord::from_elem_id(elem_id as u32);
        let prop_name = if event_name == "load" { "onload" } else { "onerror" };
        self.fire_target_event_with_prop(
            elem_id,
            event_name,
            elem,
            Some(prop_name),
            Some(elem_id as u32),
            &format!("script_chunk_{event_name}:{elem_id}"),
            None,
        );
    }

    fn fire_document_lifecycle_event(
        &mut self,
        event_name: &str,
        target: HostBuiltin,
        prop_global: Option<&str>,
        tick: &mut EventLoopTick,
    ) {
        let target_word = JsWord::from_host(target);
        self.fire_target_event_with_prop(
            0,
            event_name,
            target_word,
            prop_global,
            None,
            &format!("lifecycle_{event_name}"),
            Some(tick),
        );
    }

    fn execute_script_chunk_source(
        &mut self,
        id: u64,
        elem_id: NodeId,
        label: &str,
        source: &str,
    ) {
        let max_bytes = self.vm.policy().max_script_bytes;
        if source.len() > max_bytes {
            let trap = JsTrap::RuntimeError(format!(
                "script_bytes_exceeded:{}>{max_bytes}",
                source.len()
            ));
            self.hydration_faults
                .push(format!("script_chunk_eval_trap:{id}:{label}:{trap:?}"));
            self.vm.blocked_traps.push(trap);
            self.fire_script_chunk_event(elem_id, "error");
            return;
        }
        self.vm.fuel_limit = self.vm.fuel_used.saturating_add(self.vm.policy.max_fuel);
        if let Err(trap) = self.vm.eval_ts_with_doc(source, Some(&mut self.doc)) {
            self.hydration_faults
                .push(format!("script_chunk_eval_trap:{id}:{label}:{trap:?}"));
            if self.vm.blocked_traps.last() != Some(&trap) {
                self.vm.blocked_traps.push(trap);
            }
        } else {
            let mut dummy = EventLoopTick::default();
            self.drain_microtasks_or_record(
                &format!("script_chunk_microtask_trap:{id}:{label}"),
                &mut dummy,
            );
        }
        self.fire_script_chunk_event(elem_id, "load");
    }

    fn deliver_pending_script_chunks(
        &mut self,
        start: Instant,
        budget_us: u64,
        tick: &mut EventLoopTick,
    ) {
        let Some(loader) = self.script_loader.clone() else {
            return;
        };
        for _ in 0..MAX_DYNAMIC_SCRIPT_CHUNKS {
            if budget_us > 0
                && tick.tasks_ran > 0
                && start.elapsed().as_micros() >= u128::from(budget_us)
            {
                break;
            }
            let chunks = self.take_pending_script_chunks();
            if chunks.is_empty() {
                break;
            }
            for chunk in chunks {
                tick.tasks_ran = tick.tasks_ran.saturating_add(1);
                if chunk.url.get(..5).is_some_and(|p| p.eq_ignore_ascii_case("data:")) {
                    self.resolve_script_chunk(chunk.id, true, "");
                    continue;
                }
                let Some((elem_id, resolved)) = self.pending_script_waiters.remove(&chunk.id) else {
                    continue;
                };
                match self.gate_external_script_url(&resolved, &resolved) {
                    Ok(clean) => match (loader.0)(&clean) {
                        Ok(src) => self.execute_script_chunk_source(chunk.id, elem_id, &clean, &src),
                        Err(_) => {
                            self.vm.egress_attempts.push(resolved.clone());
                            self.hydration_faults
                                .push(format!("script_chunk_fetch_failed:{}:{resolved}", chunk.id));
                            self.fire_script_chunk_event(elem_id, "error");
                        }
                    },
                    Err(trap) => {
                        self.hydration_faults
                            .push(format!("script_chunk_blocked:{}:{resolved}:{trap:?}", chunk.id));
                        self.vm.blocked_traps.push(trap);
                        self.fire_script_chunk_event(elem_id, "error");
                    }
                }
                self.sync_timer_deadlines(self.last_tick_now_ms);
                self.relayout_if_dirty();
            }
        }
    }

    pub fn resolve_script_chunk(&mut self, id: u64, ok: bool, source: &str) {
        let Some((elem_id, resolved)) = self.pending_script_waiters.remove(&id) else {
            return;
        };
        if !ok {
            self.vm.egress_attempts.push(resolved.clone());
            self.hydration_faults
                .push(format!("script_chunk_fetch_failed:{id}:{resolved}"));
            self.fire_script_chunk_event(elem_id, "error");
        } else if resolved.get(..5).is_some_and(|p| p.eq_ignore_ascii_case("data:")) {
            match decode_data_js_url(&resolved) {
                Ok(Some(js)) => self.execute_script_chunk_source(id, elem_id, "data:", &js),
                Ok(None) => self.fire_script_chunk_event(elem_id, "load"),
                Err(trap) => {
                    self.hydration_faults
                        .push(format!("script_chunk_blocked:{id}:{resolved}:{trap:?}"));
                    self.vm.blocked_traps.push(trap);
                    self.fire_script_chunk_event(elem_id, "error");
                }
            }
        } else {
            match self.gate_external_script_url(&resolved, &resolved) {
                Ok(clean) => self.execute_script_chunk_source(id, elem_id, &clean, source),
                Err(trap) => {
                    self.hydration_faults
                        .push(format!("script_chunk_blocked:{id}:{resolved}:{trap:?}"));
                    self.vm.blocked_traps.push(trap);
                    self.fire_script_chunk_event(elem_id, "error");
                }
            }
        }
        self.finish_dom_mutation();
    }

    pub fn execute_external_script(&mut self, url: &str, source: &str) -> Result<(), String> {
        let resolved = resolve_script_url(&self.url, url);
        let script_index = self.doc.script_tags.len();
        let clean = match self.gate_external_script_url(url, &resolved) {
            Ok(c) => c,
            Err(trap) => {
                let msg = format!("external_script_blocked:{url}:{trap:?}");
                self.vm.blocked_traps.push(trap);
                self.record_script_fault(script_index, url, msg.clone());
                return Err(msg);
            }
        };
        let res = self.eval_page_script_checked(script_index, &clean, source);
        self.relayout_if_dirty();
        self.invalidate_state_hash();
        res.map_err(|trap| format!("external_script_trap:{clean}:{trap:?}"))
    }

    fn ensure_cached_css(&mut self, env: &MediaEnv) {
        let mut env = env.clone();
        env.dark_mode = self.prefers_dark;
        let mut h = 0xcbf2_9ce4_8422_2325u64;
        h = fnv1a_extend(h, self.stylesheet.as_bytes());
        for s in &self.doc.styles {
            h = fnv1a_extend(h, s.as_bytes());
        }
        let style_nodes = collect_doc_style_nodes(&self.doc);
        h = fnv1a_extend(h, style_nodes.as_bytes());
        h = fnv1a_extend(h, &env.viewport_w.to_le_bytes());
        h = fnv1a_extend(h, &env.viewport_h.to_le_bytes());
        h = fnv1a_extend(h, &[u8::from(env.dark_mode)]);
        h = fnv1a_extend(h, &self.doc.style_gen.to_le_bytes());
        h = fnv1a_extend(h, &self.doc.adopted_style_gen.to_le_bytes());
        let hit = self.cached_css.as_ref().is_some_and(|c| {
            c.key_hash == h
                && c.viewport_w == env.viewport_w
                && c.viewport_h == env.viewport_h
                && c.dark_mode == env.dark_mode
                && c.style_gen == self.doc.style_gen
                && c.adopted_style_gen == self.doc.adopted_style_gen
        });
        if !hit {
            let (rules, index) = parse_doc_rules_and_index(&self.doc, &self.stylesheet, &env);
            self.cached_css = Some(CachedStylesheet {
                key_hash: h,
                viewport_w: env.viewport_w,
                viewport_h: env.viewport_h,
                dark_mode: env.dark_mode,
                style_gen: self.doc.style_gen,
                adopted_style_gen: self.doc.adopted_style_gen,
                rules,
                index,
            });
        }
    }

    fn relayout(&mut self) {
        let mut env = MediaEnv::new(self.viewport_w, self.viewport_h);
        env.dark_mode = self.prefers_dark;
        self.ensure_cached_css(&env);
        let Some(cached) = self.cached_css.as_ref() else {
            return;
        };
        let (scene, styles, node_to_paint_cmd) =
            layout_document_v2_with_rules(&self.doc, &cached.rules, Some(&cached.index), &env);
        self.layout = scene;
        self.layout_styles = styles;
        self.node_to_paint_cmd = node_to_paint_cmd;
        self.inline_color_mask = self
            .doc
            .nodes
            .iter()
            .map(|n| match &n.kind {
                NodeKind::Element(el) if !el.inline_style.is_empty() => {
                    let mut mask = 0u8;
                    if find_inline_decl_span(&el.inline_style, "color").is_some() {
                        mask |= 1;
                    }
                    if find_inline_decl_span(&el.inline_style, "background-color").is_some() {
                        mask |= 2;
                    }
                    mask
                }
                _ => 0,
            })
            .collect();
        self.doc.paint_only_eligible = true;
        self.doc.paint_dirty_nodes.clear();
        self.last_layout_dirty_gen = self.doc.dirty_gen;
        self.last_layout_gen = self.doc.layout_dirty_gen;
        self.last_paint_gen = self.doc.paint_dirty_gen;
        self.last_dirty_rect = None;
        self.tick_full_relayout = true;
        self.effect_epoch[effect_lane::LAYOUT] =
            self.effect_epoch[effect_lane::LAYOUT].saturating_add(1);
        self.effect_epoch[effect_lane::PAINT] =
            self.effect_epoch[effect_lane::PAINT].saturating_add(1);
    }

    fn patch_element_inline_color(
        doc: &Document,
        paint_cmds: &mut [PaintCmd],
        layout_styles: &mut [StyleV2],
        last_dirty_rect: &mut Option<[i32; 4]>,
        nid: NodeId,
        el: &ElementData,
        children: &[NodeId],
        cmds: &[usize],
        prev_mask: u8,
        text_count: usize,
    ) -> bool {
        let parsed = match parse_inline_simple_color(&el.inline_style, "color") {
            Ok(Some(c)) => c,
            Ok(None) => return (prev_mask & 1) == 0,
            Err(()) => return false,
        };
        let st = &layout_styles[nid];
        if st.has_important_color
            || st.bg_clip_text
            || find_inline_decl_span(&el.inline_style, "-webkit-text-fill-color").is_some()
        {
            return false;
        }
        if parsed == st.color {
            return true;
        }
        let has_elem_child = children.iter().any(|&cid| {
            doc.nodes
                .get(cid)
                .is_some_and(|n| matches!(n.kind, NodeKind::Element(_)))
        });
        if has_elem_child || text_count == 0 {
            return false;
        }
        let st_font_mono = st.font_mono;
        let st_line_height = st.line_height;
        for &cmd_idx in cmds {
            if let Some(PaintCmd::TextRun { x, y, text, color, font_size, bold }) =
                paint_cmds.get_mut(cmd_idx)
            {
                *color = parsed;
                let w = text_width_px_styled(text, *font_size, *bold, st_font_mono);
                union_dirty_rect(
                    last_dirty_rect,
                    [*x as i32, *y as i32, w.max(1) as i32, st_line_height.max(*font_size).max(1) as i32],
                );
            }
        }
        layout_styles[nid].color = parsed;
        if children.len() == 1 {
            if let Some(cst) = layout_styles.get_mut(children[0]) {
                cst.color = parsed;
            }
        }
        true
    }

    fn patch_element_inline_bg(
        paint_cmds: &mut [PaintCmd],
        layout_styles: &mut [StyleV2],
        last_dirty_rect: &mut Option<[i32; 4]>,
        nid: NodeId,
        el: &ElementData,
        prev_mask: u8,
        fill_count: usize,
        first_fill: usize,
    ) -> bool {
        let parsed = match parse_inline_simple_color(&el.inline_style, "background-color") {
            Ok(Some(bg)) => bg,
            Ok(None) => return (prev_mask & 2) == 0,
            Err(()) => return false,
        };
        let st = &layout_styles[nid];
        if st.has_important_bg
            || st.bg_clip_text
            || parsed.a == 0
            || find_inline_decl_span(&el.inline_style, "background").is_some()
            || fill_count != 1
        {
            return false;
        }
        if parsed == st.background {
            return true;
        }
        let Some(PaintCmd::FillRect { rect, color, .. }) = paint_cmds.get_mut(first_fill) else {
            return false;
        };
        *color = parsed;
        union_dirty_rect(
            last_dirty_rect,
            [rect.x as i32, rect.y as i32, rect.w as i32, rect.h as i32],
        );
        layout_styles[nid].background = parsed;
        true
    }

    fn patch_element_paint_only(
        doc: &Document,
        paint_cmds: &mut [PaintCmd],
        layout_styles: &mut [StyleV2],
        inline_color_mask: &[u8],
        last_dirty_rect: &mut Option<[i32; 4]>,
        nid: NodeId,
        el: &ElementData,
        children: &[NodeId],
        cmds: &[usize],
    ) -> bool {
        let mut text_count = 0usize;
        let mut first_text = 0usize;
        let mut fill_count = 0usize;
        let mut first_fill = 0usize;
        for &cmd_idx in cmds {
            match paint_cmds.get(cmd_idx) {
                Some(PaintCmd::TextRun { .. }) => {
                    if text_count == 0 {
                        first_text = cmd_idx;
                    }
                    text_count = text_count.saturating_add(1);
                }
                Some(PaintCmd::FillRect { .. }) => {
                    if fill_count == 0 {
                        first_fill = cmd_idx;
                    }
                    fill_count = fill_count.saturating_add(1);
                }
                _ => {}
            }
        }
        if children.len() == 1 {
            if let Some(NodeKind::Text(new_text)) = doc.nodes.get(children[0]).map(|n| &n.kind) {
                let ok_text = if new_text.is_empty() {
                    text_count == 0
                } else {
                    text_count == 1
                        && layout_styles.get(children[0]).is_some_and(|st_child| {
                            patch_text_run(paint_cmds, first_text, new_text, st_child, last_dirty_rect)
                        })
                };
                if !ok_text {
                    return false;
                }
            }
        }
        let prev_mask = inline_color_mask[nid];
        Self::patch_element_inline_color(
            doc, paint_cmds, layout_styles, last_dirty_rect, nid, el, children, cmds, prev_mask, text_count,
        ) && Self::patch_element_inline_bg(
            paint_cmds, layout_styles, last_dirty_rect, nid, el, prev_mask, fill_count, first_fill,
        )
    }

    fn patch_paint_only(&mut self) -> bool {
        let mut dirty = std::mem::take(&mut self.doc.paint_dirty_nodes);
        if !self.doc.paint_only_eligible
            || dirty.is_empty()
            || self.layout_styles.len() != self.doc.nodes.len()
            || self.node_to_paint_cmd.len() != self.doc.nodes.len()
            || self.inline_color_mask.len() != self.doc.nodes.len()
        {
            return false;
        }
        dirty.sort_unstable();
        dirty.dedup();
        for nid in dirty {
            let Some(node) = self.doc.nodes.get(nid) else {
                return false;
            };
            let Some(cmds) = self.node_to_paint_cmd.get(nid) else {
                return false;
            };
            match &node.kind {
                NodeKind::Text(new_text) => {
                    if cmds.len() != 1 {
                        return false;
                    }
                    let Some(st) = self.layout_styles.get(nid) else {
                        return false;
                    };
                    if !patch_text_run(
                        &mut self.layout.paint_cmds,
                        cmds[0],
                        new_text,
                        st,
                        &mut self.last_dirty_rect,
                    ) {
                        return false;
                    }
                }
                NodeKind::Element(el) => {
                    if !Self::patch_element_paint_only(
                        &self.doc,
                        &mut self.layout.paint_cmds,
                        &mut self.layout_styles,
                        &self.inline_color_mask,
                        &mut self.last_dirty_rect,
                        nid,
                        el,
                        &node.children,
                        cmds,
                    ) {
                        return false;
                    }
                }
                NodeKind::Document | NodeKind::Comment(_) => return false,
            }
        }
        self.last_layout_dirty_gen = self.doc.dirty_gen;
        self.last_paint_gen = self.doc.paint_dirty_gen;
        self.effect_epoch[effect_lane::PAINT] =
            self.effect_epoch[effect_lane::PAINT].saturating_add(1);
        true
    }

    fn relayout_if_dirty(&mut self) {
        let _ = reg_webapi::sync_dirty_css_styles(&mut self.vm, &mut self.doc);
        if self.doc.layout_dirty_gen != self.last_layout_gen {
            self.relayout();
        } else if self.doc.paint_dirty_gen != self.last_paint_gen {
            if !self.patch_paint_only() {
                self.relayout();
            }
        } else if self.doc.dirty_gen != self.last_layout_dirty_gen {
            self.relayout();
        }
    }

    pub fn layout_dirty_gen(&self) -> u64 { self.last_layout_dirty_gen }

    pub fn register_mutation_observer_handler(&mut self, target: NodeId, init: MutationObserverInit, handler_global: &str) -> Result<ObserverId, JsTrap> {
        let sym = self.vm.syms.intern(handler_global);
        let cb = self.vm.globals.get(&sym).copied().ok_or_else(|| JsTrap::TypeError(format!("unknown MutationObserver handler: {handler_global}")))?;
        let obs = self.doc.create_mutation_observer();
        self.doc.observe_mutations(obs, target, init)?;
        self.mutation_callbacks.insert(obs, cb);
        Ok(obs)
    }

    pub fn register_fetch_fixture(&mut self, url: &str, body: &str) {
        self.fixtures.insert(url.to_string(), body.to_string());
        self.vm.register_fetch_fixture(url, body);
    }

    pub fn set_fetch_hook(&mut self, hook: FetchHook) {
        self.vm.set_fetch_hook(Some(hook.clone()));
        self.fetch_hook = Some(hook);
    }

    pub fn set_script_loader(&mut self, hook: FetchHook) {
        self.script_loader = Some(hook);
    }

    pub fn set_max_data_scripts(&mut self, cap: Option<usize>) {
        self.max_data_scripts = cap;
    }

    fn refresh_media_queries_and_layout(&mut self) {
        self.vm.fuel_limit = self.vm.fuel_used.saturating_add(self.vm.policy.max_fuel);
        match reg_webapi::update_media_query_lists(&mut self.vm, Some(&mut self.doc)) {
            Ok(fired) => {
                if fired > 0 {
                    let mut dummy = EventLoopTick::default();
                    self.drain_microtasks_or_record("media_query_microtask_trap", &mut dummy);
                }
            }
            Err(trap) => {
                self.hydration_faults.push(format!("media_query_trap:{trap:?}"));
                self.vm.blocked_traps.push(trap);
            }
        }
        let _ = reg_webapi::sync_dirty_css_styles(&mut self.vm, &mut self.doc);
        self.effect_epoch[effect_lane::CSS] = self.effect_epoch[effect_lane::CSS].saturating_add(1);
        self.relayout();
        self.sync_external_dirty_epochs();
        self.invalidate_state_hash();
    }

    pub fn set_viewport(&mut self, viewport_w: u32, viewport_h: u32) {
        self.viewport_w = viewport_w;
        self.viewport_h = viewport_h;
        self.sync_vm_runtime_flags();
        self.refresh_media_queries_and_layout();
    }

    fn load_external_script_tag(
        &mut self,
        script_index: usize,
        base_url: &str,
        src_url: &str,
        data_scripts_seen: &mut usize,
    ) -> bool {
        let resolved = resolve_script_url(base_url, src_url);
        if resolved.get(..5).is_some_and(|p| p.eq_ignore_ascii_case("data:")) {
            match decode_data_js_url(&resolved) {
                Ok(Some(js)) => {
                    if self.max_data_scripts.is_some_and(|cap| *data_scripts_seen >= cap) {
                        return false;
                    }
                    *data_scripts_seen = data_scripts_seen.saturating_add(1);
                    return self.eval_page_script_checked(script_index, &resolved, &js).is_ok();
                }
                Ok(None) => return false,
                Err(trap) => {
                    let err = format!("{trap:?}");
                    self.vm.blocked_traps.push(trap);
                    self.record_script_fault(script_index, &resolved, err);
                    return false;
                }
            }
        }
        let Some(loader) = self.script_loader.as_ref().or(self.fetch_hook.as_ref()).cloned() else {
            return false;
        };
        let clean = match self.gate_external_script_url(src_url, &resolved) {
            Ok(clean) => clean,
            Err(trap) => {
                let err = format!("{trap:?}");
                self.vm.blocked_traps.push(trap);
                self.record_script_fault(script_index, &resolved, err);
                return false;
            }
        };
        match (loader.0)(&clean) {
            Ok(js) => self.eval_page_script_checked(script_index, &clean, &js).is_ok(),
            Err(err) => {
                self.record_script_fault(script_index, &clean, format!("script_fetch_failed:{err}"));
                false
            }
        }
    }

    fn vm_resolve_specifier_mirror(base: &str, raw: &str) -> String {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return String::new();
        }
        let lower = trimmed.to_ascii_lowercase();
        if lower.starts_with("http://") || lower.starts_with("https://") {
            return crate::webapi::webapi_url::canonicalize_http_url(trimmed)
                .unwrap_or_else(|| trimmed.to_string());
        }
        if let Some(rest) = trimmed.strip_prefix("//") {
            let scheme = if base.trim().starts_with("http://") { "http:" } else { "https:" };
            let joined = format!("{scheme}//{rest}");
            return crate::webapi::webapi_url::canonicalize_http_url(&joined).unwrap_or(joined);
        }
        if trimmed.starts_with('/') {
            if let Some(origin) = crate::reg_intrinsics_std::url_origin(base) {
                let joined = format!("{origin}{trimmed}");
                return crate::webapi::webapi_url::canonicalize_http_url(&joined)
                    .unwrap_or(joined);
            }
            return crate::webapi::webapi_url::rfc3986_remove_dot_segments(trimmed);
        }
        let is_rel = trimmed.starts_with("./")
            || trimmed.starts_with("../")
            || trimmed == "."
            || trimmed == "..";
        if is_rel {
            let resolved = resolve_script_url(base, trimmed);
            crate::webapi::webapi_url::canonicalize_http_url(&resolved).unwrap_or(resolved)
        } else {
            trimmed.to_string()
        }
    }

    fn push_srcset_urls(base_url: &str, srcset: &str, out: &mut Vec<(String, String)>) {
        for cand in srcset.split(',') {
            if let Some(raw) = cand.split_ascii_whitespace().next().map(str::trim).filter(|s| !s.is_empty()) {
                out.push((raw.to_string(), resolve_script_url(base_url, raw)));
            }
        }
    }

    fn collect_doc_image_urls(&self) -> Vec<(String, String)> {
        let mut out = Vec::new();
        for node in &self.doc.nodes {
            let NodeKind::Element(el) = &node.kind else { continue };
            if self.doc.is_in_inert_template(node.id) {
                continue;
            }
            let is_picture_source = el.tag == "source"
                && node.parent.is_some_and(|pid| self.doc.element(pid).is_some_and(|pe| pe.tag == "picture"));
            if el.tag == "img" || is_picture_source {
                if let Some(src) = self.doc.get_attr(node.id, "src").map(str::trim).filter(|s| !s.is_empty()) {
                    out.push((src.to_string(), resolve_script_url(&self.url, src)));
                }
                if let Some(srcset) = self.doc.get_attr(node.id, "srcset") {
                    Self::push_srcset_urls(&self.url, srcset, &mut out);
                }
            }
        }
        out
    }

    fn snapshot_initial_images(&mut self) {
        self.seen_image_urls.clear();
        for (_, resolved) in self.collect_doc_image_urls() {
            self.seen_image_urls.insert(resolved);
        }
        self.last_img_scan_dirty_gen = self.doc.dirty_gen;
    }

    fn scan_dynamic_image_fetches(&mut self) -> usize {
        if self.doc.dirty_gen == self.last_img_scan_dirty_gen {
            return 0;
        }
        self.last_img_scan_dirty_gen = self.doc.dirty_gen;
        let urls = self.collect_doc_image_urls();
        let mut enqueued = 0usize;
        for (raw_url, resolved) in urls {
            if !self.seen_image_urls.insert(resolved.clone()) {
                continue;
            }
            if resolved.get(..5).is_some_and(|p| p.eq_ignore_ascii_case("data:")) {
                continue;
            }
            match self.gate_external_script_url(&raw_url, &resolved) {
                Ok(clean) => {
                    if reg_webapi::enqueue_image_fetch_vm(&mut self.vm, &clean).is_ok() {
                        enqueued = enqueued.saturating_add(1);
                    }
                }
                Err(trap) => {
                    self.vm.blocked_traps.push(trap);
                }
            }
        }
        enqueued
    }

    fn sync_external_dirty_epochs(&mut self) {
        if self.doc.dirty_gen != self.last_synced_dom_gen {
            self.last_synced_dom_gen = self.doc.dirty_gen;
            self.effect_epoch[effect_lane::DOM] =
                self.effect_epoch[effect_lane::DOM].saturating_add(1);
        }
        if self.doc.style_gen != self.last_synced_style_gen
            || self.doc.adopted_style_gen != self.last_synced_adopted_gen
            || reg_webapi::has_dirty_css_styles(&self.vm)
        {
            self.last_synced_style_gen = self.doc.style_gen;
            self.last_synced_adopted_gen = self.doc.adopted_style_gen;
            self.effect_epoch[effect_lane::CSS] =
                self.effect_epoch[effect_lane::CSS].saturating_add(1);
        }
        if self.doc.layout_dirty_gen != self.last_synced_layout_gen {
            self.last_synced_layout_gen = self.doc.layout_dirty_gen;
            self.effect_epoch[effect_lane::DOM] =
                self.effect_epoch[effect_lane::DOM].saturating_add(1);
        }
        if self.doc.paint_dirty_gen != self.last_synced_paint_gen {
            self.last_synced_paint_gen = self.doc.paint_dirty_gen;
            self.effect_epoch[effect_lane::CSS] =
                self.effect_epoch[effect_lane::CSS].saturating_add(1);
        }
        if self.doc.dirty_gen != self.last_img_scan_dirty_gen
            && self.scan_dynamic_image_fetches() > 0
        {
            self.effect_epoch[effect_lane::NET] =
                self.effect_epoch[effect_lane::NET].saturating_add(1);
        }
        if self.drain_vm_requested_modules() {
            self.effect_epoch[effect_lane::ESM] =
                self.effect_epoch[effect_lane::ESM].saturating_add(1);
        }
    }

    fn finish_dom_mutation(&mut self) {
        self.sync_timer_deadlines(self.last_tick_now_ms);
        self.relayout_if_dirty();
        self.sync_external_dirty_epochs();
        self.invalidate_state_hash();
    }

    fn sync_dynamic_import_maps(&mut self) {
        let mut to_merge: Vec<(NodeId, String)> = Vec::new();
        for node in &self.doc.nodes {
            let NodeKind::Element(el) = &node.kind else { continue };
            if el.tag != "script"
                || self.seen_importmap_nodes.contains(&node.id)
                || self.doc.is_in_inert_template(node.id)
            {
                continue;
            }
            let is_map = self
                .doc
                .get_attr(node.id, "type")
                .is_some_and(|t| t.trim().eq_ignore_ascii_case("importmap"));
            if is_map {
                to_merge.push((node.id, self.doc.text_content(node.id)));
            }
        }
        for (nid, json) in to_merge {
            self.seen_importmap_nodes.insert(nid);
            self.module_graph.import_map.merge(ImportMap::parse(&json, &self.url));
        }
    }

    fn record_bare_alias(&mut self, bare: &str, target: &str) {
        if bare.is_empty() || target.is_empty() || bare == target {
            return;
        }
        if !self.bare_module_aliases.iter().any(|(b, t)| b == bare && t == target) {
            self.bare_module_aliases.push((bare.to_string(), target.to_string()));
        }
    }

    fn sync_bare_module_aliases(&mut self) {
        let pairs = self.bare_module_aliases.clone();
        for (bare, target) in pairs {
            if let Some(&ns) = self.vm.module_namespaces.get(&target) {
                self.vm.module_namespaces.entry(bare.clone()).or_insert(ns);
            } else if let Some(src) = self.module_graph.sources.get(&target).cloned() {
                self.vm.register_module_source(bare, src);
            }
        }
    }

    fn sync_unscoped_bare_aliases_for_source(&mut self, source: &str, base_url: &str) {
        let page_url = self.url.clone();
        for raw_spec in extract_module_specifiers(source) {
            let trimmed = raw_spec.trim();
            if trimmed.is_empty() || is_url_like_specifier(trimmed) {
                continue;
            }
            let page_res = self.module_graph.resolve_specifier(trimmed, &page_url);
            let local_res = self.module_graph.resolve_specifier(trimmed, base_url);
            if page_res != trimmed && page_res == local_res {
                self.record_bare_alias(trimmed, &page_res);
            }
        }
        self.sync_bare_module_aliases();
    }

    fn upsert_module_record(
        &mut self,
        key: &str,
        base_url: &str,
        next: ModuleRecordState,
        deps: Option<Vec<String>>,
    ) {
        if key.is_empty() {
            return;
        }
        let rec = self
            .module_records
            .entry(key.to_string())
            .or_insert_with(|| ModuleRecord {
                base_url: base_url.to_string(),
                state: ModuleRecordState::Unlinked,
                deps: Vec::new(),
                pending_promises: Vec::new(),
            });
        if !base_url.is_empty() {
            rec.base_url = base_url.to_string();
        }
        if let Some(d) = deps {
            rec.deps = d;
        }
        if rec.state.can_advance_to(next) {
            rec.state = next;
        }
    }

    fn sync_module_records(&mut self) {
        let vm_ns_keys: Vec<String> = self.vm.module_namespaces.keys().cloned().collect();
        for key in vm_ns_keys {
            if !self.module_graph.failed_modules.contains(&key) {
                self.module_graph.evaluated_modules.insert(key);
            }
        }
        let failed: Vec<String> = self.module_graph.failed_modules.iter().cloned().collect();
        for key in failed {
            self.upsert_module_record(&key, &key, ModuleRecordState::Failed, None);
        }
        let evaluated: Vec<String> = self.module_graph.evaluated_modules.iter().cloned().collect();
        for key in evaluated {
            if !self.module_graph.failed_modules.contains(&key) {
                self.upsert_module_record(&key, &key, ModuleRecordState::Evaluated, None);
            }
        }
        let sources: Vec<(String, String)> = self
            .module_graph
            .sources
            .iter()
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        for (key, src) in sources {
            let base = self
                .module_records
                .get(&key)
                .map(|r| r.base_url.clone())
                .unwrap_or_else(|| key.clone());
            let deps: Vec<String> = extract_module_specifiers(&src)
                .into_iter()
                .map(|s| self.module_graph.resolve_specifier(&s, &base))
                .collect();
            let (ready, has_failed_dep) = self.module_graph_status(&key, &base);
            let next = if self.module_graph.failed_modules.contains(&key) || has_failed_dep {
                ModuleRecordState::Failed
            } else if self.module_graph.evaluated_modules.contains(&key) {
                ModuleRecordState::Evaluated
            } else if ready {
                ModuleRecordState::Linked
            } else {
                ModuleRecordState::Fetching
            };
            self.upsert_module_record(&key, &base, next, Some(deps));
        }
        let fetching: Vec<String> = self
            .module_graph
            .pending_queue
            .iter()
            .chain(self.module_graph.requested_modules.iter())
            .cloned()
            .collect();
        for key in fetching {
            if !self.module_graph.sources.contains_key(&key)
                && !self.module_graph.evaluated_modules.contains(&key)
                && !self.module_graph.failed_modules.contains(&key)
            {
                self.upsert_module_record(&key, &key, ModuleRecordState::Fetching, None);
            }
        }
        self.settle_module_record_promises();
    }

    fn settle_module_record_promises(&mut self) {
        let ready: Vec<(String, ModuleRecordState, Vec<u32>)> = self
            .module_records
            .iter_mut()
            .filter_map(|(k, rec)| {
                if rec.pending_promises.is_empty() {
                    return None;
                }
                if matches!(rec.state, ModuleRecordState::Evaluated | ModuleRecordState::Failed) {
                    let pids = std::mem::take(&mut rec.pending_promises);
                    Some((k.clone(), rec.state, pids))
                } else {
                    None
                }
            })
            .collect();
        for (key, state, pids) in ready {
            if state == ModuleRecordState::Evaluated {
                let ns = self
                    .vm
                    .module_namespaces
                    .get(&key)
                    .copied()
                    .unwrap_or(JsWord::UNDEFINED);
                for pid in pids {
                    if let Err(trap) = self.vm.settle_promise(pid, false, ns) {
                        self.vm.blocked_traps.push(trap);
                    }
                }
            } else {
                let msg = self
                    .vm
                    .alloc_str(format!("Failed to fetch dynamically imported module: {key}"));
                let err_w = self
                    .vm
                    .alloc_error_obj("TypeError", &[msg])
                    .unwrap_or(msg);
                for pid in pids {
                    if let Err(trap) = self.vm.settle_promise(pid, true, err_w) {
                        self.vm.blocked_traps.push(trap);
                    }
                }
            }
        }
    }

    fn is_stylesheet_link(&self, nid: NodeId) -> bool {
        let Some(node) = self.doc.node(nid) else {
            return false;
        };
        let NodeKind::Element(ref el) = node.kind else {
            return false;
        };
        if el.tag != "link" || self.doc.is_in_inert_template(nid) {
            return false;
        }
        let has_rel = self.doc.get_attr(nid, "rel").is_some_and(|r| {
            r.split_ascii_whitespace()
                .any(|t| t.eq_ignore_ascii_case("stylesheet"))
        });
        let has_href = self
            .doc
            .get_attr(nid, "href")
            .is_some_and(|h| !h.trim().is_empty());
        has_rel && has_href
    }

    fn snapshot_initial_stylesheets(&mut self) {
        self.seen_stylesheet_links.clear();
        let ids: Vec<NodeId> = self
            .doc
            .nodes
            .iter()
            .filter_map(|n| self.is_stylesheet_link(n.id).then_some(n.id))
            .collect();
        for id in ids {
            self.seen_stylesheet_links.insert(id);
        }
    }

    fn dispatch_dynamic_stylesheet_loads(&mut self) -> usize {
        let new_links: Vec<(NodeId, String)> = self
            .doc
            .nodes
            .iter()
            .filter_map(|n| {
                if self.seen_stylesheet_links.contains(&n.id) || !self.is_stylesheet_link(n.id) {
                    return None;
                }
                let href = self.doc.get_attr(n.id, "href")?.trim().to_string();
                Some((n.id, href))
            })
            .collect();
        let mut dispatched = 0usize;
        for (nid, href) in new_links {
            self.seen_stylesheet_links.insert(nid);
            let resolved = resolve_script_url(&self.url, &href);
            let ev_name = match self.gate_external_script_url(&href, &resolved) {
                Ok(_) => "load",
                Err(trap) => {
                    self.vm.blocked_traps.push(trap);
                    "error"
                }
            };
            let elem = JsWord::from_elem_id(nid as u32);
            let prop = if ev_name == "load" { "onload" } else { "onerror" };
            self.fire_target_event_with_prop(
                nid,
                ev_name,
                elem,
                Some(prop),
                Some(nid as u32),
                &format!("stylesheet_{ev_name}:{nid}"),
                None,
            );
            dispatched = dispatched.saturating_add(1);
        }
        dispatched
    }

    fn ensure_dynamic_root_entry(&mut self, key: &str) {
        if key.is_empty()
            || self.module_graph.evaluated_modules.contains(key)
            || self.module_graph.failed_modules.contains(key)
            || self.module_graph.root_entries.iter().any(|r| r.specifier_key == key)
        {
            return;
        }
        self.module_graph.root_entries.push(RootModuleEntry {
            script_index: self.doc.script_tags.len(),
            specifier_key: key.to_string(),
            base_url: key.to_string(),
            is_inline: false,
        });
    }

    fn drain_vm_requested_modules(&mut self) -> bool {
        self.sync_dynamic_import_maps();
        let mut added = false;
        for req_url in self.vm.drain_requested_modules() {
            let resolved = self.module_graph.resolve_specifier(&req_url, &self.url);
            if resolved != req_url {
                self.record_bare_alias(&req_url, &resolved);
            }
            if let Some(&ns) = self.vm.module_namespaces.get(&resolved) {
                if req_url != resolved {
                    self.vm.module_namespaces.insert(req_url, ns);
                }
                continue;
            }
            if self.module_graph.sources.contains_key(&resolved) {
                self.ensure_dynamic_root_entry(&resolved);
                added = true;
            } else if self.module_graph.enqueue_url(resolved.clone()) {
                self.ensure_dynamic_root_entry(&resolved);
                added = true;
            }
        }
        for (req_url, pid) in self.vm.drain_pending_dynamic_imports() {
            let resolved = self.module_graph.resolve_specifier(&req_url, &self.url);
            if resolved != req_url {
                self.record_bare_alias(&req_url, &resolved);
            }
            let state = if self.module_graph.failed_modules.contains(&resolved) {
                ModuleRecordState::Failed
            } else if self.module_graph.evaluated_modules.contains(&resolved)
                || self.vm.module_namespaces.contains_key(&resolved)
            {
                ModuleRecordState::Evaluated
            } else if self.module_graph.sources.contains_key(&resolved) {
                self.ensure_dynamic_root_entry(&resolved);
                ModuleRecordState::Fetching
            } else {
                if self.module_graph.enqueue_url(resolved.clone()) {
                    self.ensure_dynamic_root_entry(&resolved);
                }
                ModuleRecordState::Fetching
            };
            self.upsert_module_record(&resolved, &resolved, state, None);
            if let Some(rec) = self.module_records.get_mut(&resolved) {
                if !rec.pending_promises.contains(&pid) {
                    rec.pending_promises.push(pid);
                }
            }
            added = true;
        }
        self.sync_bare_module_aliases();
        self.sync_module_records();
        added
    }

    fn module_graph_status(&self, root_key: &str, root_base: &str) -> (bool, bool) {
        let mut stack = vec![(root_key.to_string(), root_base.to_string())];
        let mut visited = HashSet::new();
        let mut ready = true;
        while let Some((key, base)) = stack.pop() {
            if !visited.insert(key.clone()) {
                continue;
            }
            if self.module_graph.failed_modules.contains(&key) {
                return (false, true);
            }
            if self.module_graph.evaluated_modules.contains(&key) {
                continue;
            }
            let Some(src) = self.module_graph.sources.get(&key) else {
                ready = false;
                continue;
            };
            for raw_spec in extract_module_specifiers(src) {
                let dep_key = self.module_graph.resolve_specifier(&raw_spec, &base);
                if dep_key == key {
                    continue;
                }
                if self.module_graph.failed_modules.contains(&dep_key) {
                    return (false, true);
                }
                if self.module_graph.sources.contains_key(&dep_key)
                    || self.module_graph.evaluated_modules.contains(&dep_key)
                {
                    stack.push((dep_key.clone(), dep_key));
                } else if crate::browser::module_loader::is_url_like_specifier(&dep_key)
                    || self.module_graph.requested_modules.contains(&dep_key)
                {
                    ready = false;
                }
            }
        }
        (ready, false)
    }

    fn eval_module_dfs(
        &mut self,
        key: &str,
        base_url: &str,
        script_index: usize,
        is_inline: bool,
        visiting: &mut HashSet<String>,
    ) -> Result<usize, JsTrap> {
        if self.module_graph.evaluated_modules.contains(key) {
            return Ok(0);
        }
        if self.module_graph.failed_modules.contains(key) {
            return Err(JsTrap::RuntimeError(format!("module_failed:{key}")));
        }
        if visiting.contains(key) {
            if !self.vm.module_namespaces.contains_key(key) {
                if let Ok(ns) = self.vm.alloc_obj(None) {
                    self.vm.module_namespaces.insert(key.to_string(), ns);
                }
            }
            return Ok(0);
        }
        let Some(source) = self.module_graph.sources.get(key).cloned() else {
            return Err(JsTrap::RuntimeError(format!("module_missing:{key}")));
        };
        visiting.insert(key.to_string());

        let raw_specs = extract_module_specifiers(&source);
        let mut deps: Vec<(String, String)> = Vec::with_capacity(raw_specs.len());
        let mut executed_count = 0usize;
        for raw_spec in raw_specs {
            let dep_key = self.module_graph.resolve_specifier(&raw_spec, base_url);
            if dep_key != key {
                if self.module_graph.failed_modules.contains(&dep_key) {
                    visiting.remove(key);
                    self.module_graph.failed_modules.insert(key.to_string());
                    return Err(JsTrap::RuntimeError(format!("module_failed:{dep_key}")));
                }
                if self.module_graph.sources.contains_key(&dep_key)
                    || self.module_graph.evaluated_modules.contains(&dep_key)
                {
                    match self.eval_module_dfs(&dep_key, &dep_key, script_index, false, visiting) {
                        Ok(cnt) => executed_count = executed_count.saturating_add(cnt),
                        Err(trap) => {
                            visiting.remove(key);
                            self.module_graph.failed_modules.insert(key.to_string());
                            return Err(trap);
                        }
                    }
                }
            }
            deps.push((raw_spec, dep_key));
        }

        let mut saved_aliases: Vec<(String, Option<JsWord>)> = Vec::new();
        let mut persistent_bare: Vec<(String, String)> = Vec::new();
        for (raw_spec, dep_key) in &deps {
            let trimmed = raw_spec.trim();
            let vm_key = Self::vm_resolve_specifier_mirror(key, raw_spec);
            if vm_key != *dep_key {
                if let Some(&dep_ns) = self.vm.module_namespaces.get(dep_key) {
                    let is_unscoped = !is_url_like_specifier(trimmed)
                        && self.module_graph.resolve_specifier(trimmed, &self.url) == *dep_key;
                    if is_unscoped {
                        persistent_bare.push((vm_key.clone(), dep_key.clone()));
                    } else if !saved_aliases.iter().any(|(k, _)| k == &vm_key) {
                        let prev = self.vm.module_namespaces.get(&vm_key).copied();
                        saved_aliases.push((vm_key.clone(), prev));
                    }
                    self.vm.module_namespaces.insert(vm_key, dep_ns);
                }
            }
        }
        for (bare, target) in persistent_bare {
            self.record_bare_alias(&bare, &target);
        }

        self.vm.fuel_limit = self.vm.fuel_used.saturating_add(self.vm.policy.max_fuel);
        let eval_res = if source.len() > self.vm.policy().max_script_bytes {
            let trap = JsTrap::RuntimeError(format!(
                "script_bytes_exceeded:{}>{}",
                source.len(),
                self.vm.policy().max_script_bytes
            ));
            self.vm.blocked_traps.push(trap.clone());
            Err(trap)
        } else {
            self.vm.eval_module_with_doc(key, &source, Some(&mut self.doc))
        };

        for (alias_key, prev_opt) in saved_aliases.into_iter().rev() {
            match prev_opt {
                Some(prev_ns) => {
                    self.vm.module_namespaces.insert(alias_key, prev_ns);
                }
                None => {
                    self.vm.module_namespaces.remove(&alias_key);
                }
            }
        }

        visiting.remove(key);
        match eval_res {
            Ok(_) => {
                self.module_graph.evaluated_modules.insert(key.to_string());
                Ok(executed_count.saturating_add(1))
            }
            Err(trap) => {
                if self.vm.blocked_traps.last() != Some(&trap) {
                    self.vm.blocked_traps.push(trap.clone());
                }
                let fault_label = if is_inline { "<inline-module>" } else { key };
                self.record_script_fault(script_index, fault_label, format!("{trap:?}"));
                self.module_graph.failed_modules.insert(key.to_string());
                Err(trap)
            }
        }
    }

    fn evaluate_ready_module_roots(&mut self) -> (usize, usize) {
        let roots = self.module_graph.root_entries.clone();
        let mut roots_succeeded = 0usize;
        let mut any_ran = 0usize;
        for root in roots {
            if self.module_graph.evaluated_modules.contains(&root.specifier_key)
                || self.module_graph.failed_modules.contains(&root.specifier_key)
            {
                continue;
            }
            let (ready, has_failed_dep) =
                self.module_graph_status(&root.specifier_key, &root.base_url);
            if has_failed_dep {
                self.module_graph.failed_modules.insert(root.specifier_key);
                continue;
            }
            if !ready {
                continue;
            }
            let mut visiting = HashSet::new();
            match self.eval_module_dfs(
                &root.specifier_key,
                &root.base_url,
                root.script_index,
                root.is_inline,
                &mut visiting,
            ) {
                Ok(cnt) if cnt > 0 => {
                    self.module_scripts_executed = self.module_scripts_executed.saturating_add(1);
                    roots_succeeded = roots_succeeded.saturating_add(1);
                    any_ran = any_ran.saturating_add(cnt);
                }
                Ok(_) => {}
                Err(_) => {
                    any_ran = any_ran.saturating_add(1);
                }
            }
        }
        self.sync_bare_module_aliases();
        self.sync_module_records();
        (roots_succeeded, any_ran)
    }

    fn pump_module_loader(&mut self) -> bool {
        let Some(loader) = self.script_loader.as_ref().or(self.fetch_hook.as_ref()).cloned() else {
            return false;
        };
        let mut fetched_any = false;
        for _ in 0..MAX_DYNAMIC_SCRIPT_CHUNKS {
            let pending = self.module_graph.pending_urls();
            if pending.is_empty() {
                break;
            }
            let mut progressed = false;
            for mod_url in pending {
                match self.gate_external_script_url(&mod_url, &mod_url) {
                    Ok(clean) => match (loader.0)(&clean) {
                        Ok(src) => {
                            if src.len() > self.vm.policy().max_script_bytes {
                                let trap = JsTrap::RuntimeError(format!(
                                    "script_bytes_exceeded:{}>{}",
                                    src.len(),
                                    self.vm.policy().max_script_bytes
                                ));
                                self.module_graph
                                    .pending_queue
                                    .retain(|u| u != &clean && u != &mod_url);
                                self.module_graph.failed_modules.insert(clean.clone());
                                self.module_graph.failed_modules.insert(mod_url.clone());
                                self.vm.blocked_traps.push(trap.clone());
                                self.record_script_fault(
                                    self.doc.script_tags.len(),
                                    &clean,
                                    format!("{trap:?}"),
                                );
                            } else {
                                self.vm.register_module_source(clean.clone(), src.clone());
                                let _ = self.module_graph.register_source(
                                    clean.clone(),
                                    &clean,
                                    src.clone(),
                                );
                                if mod_url != clean {
                                    self.vm.register_module_source(mod_url.clone(), src.clone());
                                    let _ = self.module_graph.register_source(
                                        mod_url.clone(),
                                        &clean,
                                        src.clone(),
                                    );
                                }
                                self.sync_unscoped_bare_aliases_for_source(&src, &clean);
                                self.effect_epoch[effect_lane::NET] =
                                    self.effect_epoch[effect_lane::NET].saturating_add(1);
                                fetched_any = true;
                                progressed = true;
                            }
                        }
                        Err(err) => {
                            self.module_graph
                                .pending_queue
                                .retain(|u| u != &clean && u != &mod_url);
                            self.module_graph.failed_modules.insert(clean.clone());
                            self.module_graph.failed_modules.insert(mod_url.clone());
                            self.record_script_fault(
                                self.doc.script_tags.len(),
                                &clean,
                                format!("module_fetch_failed:{err}"),
                            );
                        }
                    },
                    Err(trap) => {
                        self.module_graph.pending_queue.retain(|u| u != &mod_url);
                        self.module_graph.failed_modules.insert(mod_url.clone());
                        self.vm.blocked_traps.push(trap.clone());
                        self.record_script_fault(
                            self.doc.script_tags.len(),
                            &mod_url,
                            format!("{trap:?}"),
                        );
                    }
                }
            }
            if !progressed {
                break;
            }
        }
        self.sync_bare_module_aliases();
        self.sync_module_records();
        fetched_any
    }

    pub fn clear_preseeded_modules(&mut self) {
        self.preseeded_modules.clear();
    }

    pub fn preseed_module_source(&mut self, url: &str, source: &str) {
        let trimmed = url.trim();
        if trimmed.is_empty() {
            return;
        }
        let mapped = self.module_graph.resolve_specifier(trimmed, &self.url);
        let key = if self.url == "about:blank" {
            trimmed.to_string()
        } else if !is_url_like_specifier(trimmed) {
            if mapped != trimmed {
                mapped
            } else {
                trimmed.to_string()
            }
        } else {
            let resolved = resolve_script_url(&self.url, trimmed);
            if !url_has_path_smuggling(&resolved) {
                crate::webapi::webapi_url::canonicalize_http_url(&resolved).unwrap_or(resolved)
            } else {
                resolved
            }
        };
        if key.is_empty() {
            return;
        }
        self.preseeded_modules.insert(key.clone(), source.to_string());
        if source.len() <= self.vm.policy().max_script_bytes
            && !url_has_path_smuggling(&key)
            && check_url_hygiene(&key).is_ok()
        {
            self.vm.register_module_source(key.clone(), source.to_string());
            if trimmed != key && !trimmed.starts_with('.') {
                self.record_bare_alias(trimmed, &key);
                self.vm.register_module_source(trimmed.to_string(), source.to_string());
            }
            let _ = self.module_graph.register_source(key.clone(), &key, source.to_string());
            self.sync_unscoped_bare_aliases_for_source(source, &key);
        }
    }

    pub fn pending_module_urls(&self) -> Vec<String> {
        let mut out = self.module_graph.pending_urls();
        let mut seen: HashSet<String> = out.iter().cloned().collect();
        for req in &self.vm.requested_modules {
            let resolved = self.module_graph.resolve_specifier(req, &self.url);
            if !resolved.is_empty()
                && !self.module_graph.delivered_modules.contains(&resolved)
                && !self.module_graph.failed_modules.contains(&resolved)
                && seen.insert(resolved.clone())
            {
                out.push(resolved);
            }
        }
        out
    }

    pub fn deliver_module_source(&mut self, url: &str, source: &str) {
        let key = resolve_script_url(&self.url, url);
        if key.is_empty()
            || self.module_graph.delivered_modules.contains(&key)
            || self.module_graph.failed_modules.contains(&key)
        {
            return;
        }
        let clean = match self.gate_external_script_url(url, &key) {
            Ok(c) => c,
            Err(trap) => {
                self.module_graph.pending_queue.retain(|u| u != &key);
                self.module_graph.failed_modules.insert(key.clone());
                self.vm.blocked_traps.push(trap.clone());
                self.record_script_fault(self.doc.script_tags.len(), &key, format!("{trap:?}"));
                return;
            }
        };
        if source.len() > self.vm.policy().max_script_bytes {
            let trap = JsTrap::RuntimeError(format!(
                "script_bytes_exceeded:{}>{}",
                source.len(),
                self.vm.policy().max_script_bytes
            ));
            self.module_graph.pending_queue.retain(|u| u != &clean);
            self.module_graph.failed_modules.insert(clean.clone());
            self.vm.blocked_traps.push(trap.clone());
            self.record_script_fault(self.doc.script_tags.len(), &clean, format!("{trap:?}"));
            return;
        }
        self.sync_dynamic_import_maps();
        self.vm.register_module_source(clean.clone(), source.to_string());
        let raw_trimmed = url.trim();
        if raw_trimmed != clean && !raw_trimmed.starts_with('.') {
            self.vm.register_module_source(raw_trimmed.to_string(), source.to_string());
        }
        let canon_pending: Vec<String> = self
            .module_graph
            .pending_urls()
            .into_iter()
            .filter(|p| {
                p != &clean
                    && crate::webapi::webapi_url::canonicalize_http_url(p).as_deref()
                        == Some(clean.as_str())
            })
            .collect();
        for p in canon_pending {
            self.vm.register_module_source(p.clone(), source.to_string());
            let _ = self.module_graph.register_source(p, &clean, source.to_string());
        }
        let _ = self.module_graph.register_source(clean.clone(), &clean, source.to_string());
        self.sync_unscoped_bare_aliases_for_source(source, &clean);
        self.effect_epoch[effect_lane::NET] =
            self.effect_epoch[effect_lane::NET].saturating_add(1);
        let (esm_dirty, _) = self.drain_and_settle_esm("module", None);
        if esm_dirty {
            self.effect_epoch[effect_lane::ESM] =
                self.effect_epoch[effect_lane::ESM].saturating_add(1);
        }
        self.finish_dom_mutation();
    }

    fn drain_and_settle_esm(
        &mut self,
        trap_prefix: &str,
        mut tick_opt: Option<&mut EventLoopTick>,
    ) -> (bool, usize) {
        let mut esm_dirty = false;
        let mut total_ran = 0usize;
        for _ in 0..8 {
            let mut round_progressed = false;
            if self.drain_vm_requested_modules() {
                esm_dirty = true;
                round_progressed = true;
            }
            if self.pump_module_loader() {
                self.effect_epoch[effect_lane::NET] =
                    self.effect_epoch[effect_lane::NET].saturating_add(1);
                esm_dirty = true;
                round_progressed = true;
            }
            let (_, ran_any) = self.evaluate_ready_module_roots();
            if ran_any > 0 {
                total_ran = total_ran.saturating_add(ran_any);
                esm_dirty = true;
                round_progressed = true;
            }
            self.sync_bare_module_aliases();
            self.sync_module_records();
            if !self.vm.microtasks.is_empty() || self.doc.mutation_observers.has_pending_records() {
                let mut dummy = EventLoopTick::default();
                let tick_ref = tick_opt.as_deref_mut().unwrap_or(&mut dummy);
                self.drain_microtasks_or_record(&format!("{trap_prefix}_microtask_trap"), tick_ref);
                round_progressed = true;
                esm_dirty = true;
            }
            if self.drain_vm_requested_modules() {
                esm_dirty = true;
                round_progressed = true;
            }
            if !round_progressed {
                break;
            }
        }
        (esm_dirty, total_ran)
    }

    fn sync_stage_seen(&mut self, stage: usize, mask: u8) {
        sync_stage_row_seen(&mut self.stage_last_seen[stage], &self.effect_epoch, mask);
    }

    pub fn settle_universal_frame(&mut self, max_cycles: u8) -> u8 {
        self.sync_external_dirty_epochs();
        if !self.vm.microtasks.is_empty() || self.doc.mutation_observers.has_pending_records() {
            self.effect_epoch[effect_lane::ESM] =
                self.effect_epoch[effect_lane::ESM].saturating_add(1);
        }
        let mut cycles = 0u8;
        while cycles < max_cycles {
            let mut any_ran = false;
            for stage in 0..5 {
                let read_mask = stage_read_mask(stage);
                if !stage_row_dirty(&self.stage_last_seen[stage], &self.effect_epoch, read_mask) {
                    continue;
                }
                any_ran = true;
                self.stage_run_counts[stage] = self.stage_run_counts[stage].saturating_add(1);
                match stage {
                    STAGE_ESM => {
                        self.sync_dynamic_import_maps();
                        let mut new_dyn = self.drain_vm_requested_modules();
                        let fetched = self.pump_module_loader();
                        let (_, ran_any) = self.evaluate_ready_module_roots();
                        self.sync_bare_module_aliases();
                        self.sync_module_records();
                        let mut dummy = EventLoopTick::default();
                        if !self.vm.microtasks.is_empty()
                            || self.doc.mutation_observers.has_pending_records()
                        {
                            self.vm.fuel_limit =
                                self.vm.fuel_used.saturating_add(self.vm.policy.max_fuel);
                            self.drain_microtasks_or_record("settler_esm_microtask_trap", &mut dummy);
                        }
                        if self.drain_vm_requested_modules() {
                            new_dyn = true;
                        }
                        self.sync_bare_module_aliases();
                        self.sync_module_records();
                        if !self.vm.microtasks.is_empty()
                            || self.doc.mutation_observers.has_pending_records()
                        {
                            self.vm.fuel_limit =
                                self.vm.fuel_used.saturating_add(self.vm.policy.max_fuel);
                            self.drain_microtasks_or_record(
                                "settler_esm_post_microtask_trap",
                                &mut dummy,
                            );
                            if self.drain_vm_requested_modules() {
                                new_dyn = true;
                            }
                        }
                        let more_pending = !self.vm.microtasks.is_empty()
                            || self.doc.mutation_observers.has_pending_records()
                            || (self.script_loader.is_some()
                                && !self.module_graph.pending_queue.is_empty());
                        if new_dyn || ran_any > 0 || more_pending {
                            self.effect_epoch[effect_lane::ESM] =
                                self.effect_epoch[effect_lane::ESM].saturating_add(1);
                        }
                        if fetched {
                            self.effect_epoch[effect_lane::NET] =
                                self.effect_epoch[effect_lane::NET].saturating_add(1);
                        }
                        self.sync_external_dirty_epochs();
                        self.sync_stage_seen(STAGE_ESM, stage_read_mask(STAGE_ESM));
                        if new_dyn || more_pending {
                            self.stage_last_seen[STAGE_ESM][effect_lane::ESM] =
                                self.effect_epoch[effect_lane::ESM].saturating_sub(1);
                        }
                    }
                    STAGE_STYLE => {
                        let css_links = self.dispatch_dynamic_stylesheet_loads();
                        if css_links > 0 {
                            self.effect_epoch[effect_lane::ESM] =
                                self.effect_epoch[effect_lane::ESM].saturating_add(1);
                        }
                        let had_dirty = reg_webapi::has_dirty_css_styles(&self.vm);
                        let _ = reg_webapi::sync_dirty_css_styles(&mut self.vm, &mut self.doc);
                        let style_changed = had_dirty
                            || css_links > 0
                            || self.doc.style_gen != self.last_synced_style_gen
                            || self.doc.adopted_style_gen != self.last_synced_adopted_gen
                            || self.cached_css.as_ref().is_none_or(|c| {
                                c.dark_mode != self.prefers_dark
                                    || c.viewport_w != self.viewport_w
                                    || c.viewport_h != self.viewport_h
                                    || c.style_gen != self.doc.style_gen
                                    || c.adopted_style_gen != self.doc.adopted_style_gen
                            });
                        if style_changed {
                            self.last_synced_style_gen = self.doc.style_gen;
                            self.last_synced_adopted_gen = self.doc.adopted_style_gen;
                            self.effect_epoch[effect_lane::CSS] =
                                self.effect_epoch[effect_lane::CSS].saturating_add(1);
                        }
                        self.sync_stage_seen(STAGE_STYLE, stage_read_mask(STAGE_STYLE));
                    }
                    STAGE_LAYOUT => {
                        let need_full = self.doc.layout_dirty_gen != self.last_layout_gen
                            || self.doc.dirty_gen != self.last_layout_dirty_gen
                            || self.cached_css.as_ref().is_none_or(|c| {
                                c.dark_mode != self.prefers_dark
                                    || c.viewport_w != self.viewport_w
                                    || c.viewport_h != self.viewport_h
                                    || c.style_gen != self.doc.style_gen
                                    || c.adopted_style_gen != self.doc.adopted_style_gen
                            });
                        if need_full {
                            self.relayout();
                        } else if self.doc.paint_dirty_gen != self.last_paint_gen
                            && !self.patch_paint_only()
                        {
                            self.relayout();
                        }
                        self.last_synced_dom_gen = self.doc.dirty_gen;
                        self.last_synced_layout_gen = self.doc.layout_dirty_gen;
                        self.last_synced_paint_gen = self.doc.paint_dirty_gen;
                        self.sync_stage_seen(STAGE_LAYOUT, stage_read_mask(STAGE_LAYOUT));
                    }
                    STAGE_OBSERVERS => {
                        let vw = self.viewport_w.max(1) as f32;
                        let vh = self.viewport_h.max(1) as f32;
                        self.vm.fuel_limit =
                            self.vm.fuel_used.saturating_add(self.vm.policy.max_fuel);
                        match reg_webapi::evaluate_viewport_observers(
                            &mut self.vm,
                            &mut self.doc,
                            &self.layout,
                            vw,
                            vh,
                        ) {
                            Ok((int_cnt, res_cnt)) => {
                                if int_cnt > 0 || res_cnt > 0 {
                                    let mut dummy = EventLoopTick::default();
                                    self.drain_microtasks_or_record(
                                        "settler_observer_microtask_trap",
                                        &mut dummy,
                                    );
                                    if self.drain_vm_requested_modules() {
                                        self.effect_epoch[effect_lane::ESM] =
                                            self.effect_epoch[effect_lane::ESM].saturating_add(1);
                                    }
                                    self.sync_external_dirty_epochs();
                                }
                            }
                            Err(trap) => {
                                self.hydration_faults
                                    .push(format!("settler_observer_trap:{trap:?}"));
                                self.vm.blocked_traps.push(trap);
                            }
                        }
                        self.sync_stage_seen(STAGE_OBSERVERS, stage_read_mask(STAGE_OBSERVERS));
                    }
                    STAGE_PAINT => {
                        if self.doc.paint_dirty_gen != self.last_paint_gen
                            && !self.patch_paint_only()
                        {
                            self.relayout();
                        }
                        self.last_synced_paint_gen = self.doc.paint_dirty_gen;
                        self.sync_stage_seen(STAGE_PAINT, stage_read_mask(STAGE_PAINT));
                    }
                    _ => {}
                }
            }
            if !any_ran {
                break;
            }
            cycles = cycles.saturating_add(1);
        }
        if cycles > 0 {
            self.sync_timer_deadlines(self.last_tick_now_ms);
            self.invalidate_state_hash();
        }
        cycles
    }

    pub fn load_page(
        &mut self,
        url: &str,
        html: &str,
        css: &str,
        policy: JsPolicy,
    ) -> Result<PageLoadReport, BrowserError> {
        self.url = url.to_string();
        self.epoch = self.epoch.saturating_add(1);
        self.stylesheet = css.to_string();
        self.doc = parse_html5(html);
        self.doc.allow_dynamic_style = true;
        self.doc.allow_airlocked_script_src = true;
        self.cached_css = None;
        self.last_layout_gen = 0;
        self.last_paint_gen = 0;
        self.last_dirty_rect = None;
        self.tick_full_relayout = true;
        self.mutation_callbacks.clear();
        self.seen_image_urls.clear();
        self.last_img_scan_dirty_gen = 0;
        self.module_graph.clear();
        self.module_records.clear();
        self.seen_stylesheet_links.clear();
        self.snapshot_initial_stylesheets();
        self.seen_importmap_nodes.clear();
        self.bare_module_aliases.clear();
        self.module_scripts_executed = 0;
        self.effect_epoch = [0; 6];
        self.stage_last_seen = [[0; 6]; 5];
        self.stage_run_counts = [0; 5];
        self.timer_due_ms.clear();
        self.last_tick_now_ms = 0;
        self.dom_content_loaded_fired = false;
        self.window_load_fired = false;
        self.pending_script_waiters.clear();
        self.hydration_faults.clear();
        self.load_page_faults.clear();
        self.vm = RegVm::new(policy);
        self.vm.doc_ready_state = "loading";
        self.vm.set_page_url(url);
        self.sync_vm_runtime_flags();
        self.vm.set_fetch_hook(self.fetch_hook.clone());
        for (k, v) in &self.fixtures {
            self.vm.register_fetch_fixture(k, v);
        }

        let plan = build_html_script_plan(&self.doc, url);
        self.module_graph.import_map = plan.import_map;
        for node in &self.doc.nodes {
            if let NodeKind::Element(el) = &node.kind {
                if el.tag == "script"
                    && self
                        .doc
                        .get_attr(node.id, "type")
                        .is_some_and(|t| t.trim().eq_ignore_ascii_case("importmap"))
                {
                    self.seen_importmap_nodes.insert(node.id);
                }
            }
        }
        let preseeded: Vec<(String, String)> = self
            .preseeded_modules
            .iter()
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        for (raw_url, src) in preseeded {
            if src.len() > self.vm.policy().max_script_bytes {
                continue;
            }
            let trimmed = raw_url.trim();
            let resolved = if !is_url_like_specifier(trimmed) {
                let mapped = self.module_graph.resolve_specifier(trimmed, url);
                if mapped != trimmed {
                    mapped
                } else {
                    trimmed.to_string()
                }
            } else {
                resolve_script_url(url, &raw_url)
            };
            if url_has_path_smuggling(&raw_url) || url_has_path_smuggling(&resolved) {
                continue;
            }
            let resolved = crate::webapi::webapi_url::canonicalize_http_url(&resolved)
                .unwrap_or(resolved);
            if check_url_hygiene(&resolved).is_err() {
                continue;
            }
            if !self.vm.policy().net.allowed_hosts.is_empty()
                && check_egress_url(&resolved, &self.vm.policy().net).is_err()
            {
                continue;
            }
            self.vm.register_module_source(resolved.clone(), src.clone());
            if trimmed != resolved && !trimmed.starts_with('.') {
                self.record_bare_alias(trimmed, &resolved);
                self.vm.register_module_source(trimmed.to_string(), src.clone());
            }
            let _ = self.module_graph.register_source(resolved.clone(), &resolved, src.clone());
            self.sync_unscoped_bare_aliases_for_source(&src, &resolved);
        }
        for preload_url in plan.modulepreload_urls {
            if !url_has_path_smuggling(&preload_url) {
                let canon_preload = crate::webapi::webapi_url::canonicalize_http_url(&preload_url)
                    .unwrap_or(preload_url);
                if check_url_hygiene(&canon_preload).is_ok() {
                    let _ = self.module_graph.enqueue_url(canon_preload);
                }
            }
        }
        let _ = self.pump_module_loader();
        self.sync_bare_module_aliases();
        self.sync_module_records();

        let mut scripts_executed: usize = 0;
        let mut data_scripts_seen: usize = 0;
        for step in plan.steps {
            if !step.is_module {
                let ran = match &step.tag {
                    ScriptTag::Inline(src) => self
                        .eval_page_script_checked(step.script_index, "<inline>", src)
                        .is_ok(),
                    ScriptTag::External(src_url) => self.load_external_script_tag(
                        step.script_index,
                        url,
                        src_url,
                        &mut data_scripts_seen,
                    ),
                };
                if ran {
                    scripts_executed = scripts_executed.saturating_add(1);
                }
            } else {
                match step.tag {
                    ScriptTag::Inline(src) => {
                        let key = format!("{url}#inline-module-{}", step.script_index);
                        self.vm.register_module_source(key.clone(), src.clone());
                        let _ = self.module_graph.register_source(key.clone(), url, src);
                        self.module_graph.root_entries.push(RootModuleEntry {
                            script_index: step.script_index,
                            specifier_key: key,
                            base_url: url.to_string(),
                            is_inline: true,
                        });
                    }
                    ScriptTag::External(src_url) => {
                        let resolved = resolve_script_url(url, &src_url);
                        if resolved.get(..5).is_some_and(|p| p.eq_ignore_ascii_case("data:")) {
                            match decode_data_js_url(&resolved) {
                                Ok(Some(js)) => {
                                    if self.max_data_scripts.is_none_or(|cap| data_scripts_seen < cap) {
                                        data_scripts_seen = data_scripts_seen.saturating_add(1);
                                        self.vm.register_module_source(resolved.clone(), js.clone());
                                        let _ = self.module_graph.register_source(
                                            resolved.clone(),
                                            url,
                                            js,
                                        );
                                        self.module_graph.root_entries.push(RootModuleEntry {
                                            script_index: step.script_index,
                                            specifier_key: resolved,
                                            base_url: url.to_string(),
                                            is_inline: false,
                                        });
                                    }
                                }
                                Ok(None) => {}
                                Err(trap) => {
                                    let err = format!("{trap:?}");
                                    self.vm.blocked_traps.push(trap);
                                    self.record_script_fault(step.script_index, &resolved, err);
                                }
                            }
                        } else {
                            match self.gate_external_script_url(&src_url, &resolved) {
                                Ok(clean) => {
                                    let _ = self.module_graph.enqueue_url(clean.clone());
                                    self.module_graph.root_entries.push(RootModuleEntry {
                                        script_index: step.script_index,
                                        specifier_key: clean.clone(),
                                        base_url: clean,
                                        is_inline: false,
                                    });
                                }
                                Err(trap) => {
                                    let err = format!("{trap:?}");
                                    self.vm.blocked_traps.push(trap);
                                    self.record_script_fault(step.script_index, &resolved, err);
                                }
                            }
                        }
                    }
                }
            }
        }

        let _ = self.pump_module_loader();
        let (mod_roots_ok, mod_ran) = self.evaluate_ready_module_roots();
        scripts_executed = scripts_executed.saturating_add(mod_roots_ok);
        if mod_ran > 0
            || !self.vm.microtasks.is_empty()
            || self.doc.mutation_observers.has_pending_records()
        {
            self.effect_epoch[effect_lane::ESM] =
                self.effect_epoch[effect_lane::ESM].saturating_add(1);
            let mut dummy = EventLoopTick::default();
            self.drain_microtasks_or_record("load_module_microtask_trap", &mut dummy);
        }
        let mut new_dyn = self.drain_vm_requested_modules();
        if new_dyn {
            self.effect_epoch[effect_lane::ESM] =
                self.effect_epoch[effect_lane::ESM].saturating_add(1);
        }
        self.sync_bare_module_aliases();
        self.sync_module_records();
        if !self.vm.microtasks.is_empty() || self.doc.mutation_observers.has_pending_records() {
            let mut dummy = EventLoopTick::default();
            self.drain_microtasks_or_record("load_post_sync_microtask_trap", &mut dummy);
            if self.drain_vm_requested_modules() {
                new_dyn = true;
                self.effect_epoch[effect_lane::ESM] =
                    self.effect_epoch[effect_lane::ESM].saturating_add(1);
            }
        }

        if !self.cooperative_event_loop {
            self.vm.doc_ready_state = "complete";
        }
        self.sync_timer_deadlines(self.last_tick_now_ms);
        self.relayout();
        self.snapshot_initial_images();
        let has_unseen_stylesheets = self
            .doc
            .nodes
            .iter()
            .any(|n| !self.seen_stylesheet_links.contains(&n.id) && self.is_stylesheet_link(n.id));
        self.last_synced_dom_gen = self.doc.dirty_gen;
        self.last_synced_style_gen = self.doc.style_gen;
        self.last_synced_adopted_gen = self.doc.adopted_style_gen;
        self.last_synced_layout_gen = self.doc.layout_dirty_gen;
        self.last_synced_paint_gen = self.doc.paint_dirty_gen;
        if self.effect_epoch[effect_lane::LAYOUT] == 0 {
            self.effect_epoch[effect_lane::LAYOUT] = 1;
        }
        if self.effect_epoch[effect_lane::PAINT] == 0 {
            self.effect_epoch[effect_lane::PAINT] = 1;
        }
        if has_unseen_stylesheets && self.effect_epoch[effect_lane::CSS] == 0 {
            self.effect_epoch[effect_lane::CSS] = 1;
        }
        for stage in [STAGE_ESM, STAGE_STYLE, STAGE_LAYOUT, STAGE_PAINT] {
            self.stage_last_seen[stage] = self.effect_epoch;
        }
        if has_unseen_stylesheets {
            self.stage_last_seen[STAGE_STYLE][effect_lane::CSS] =
                self.effect_epoch[effect_lane::CSS].saturating_sub(1);
        }
        if new_dyn || !self.module_graph.pending_queue.is_empty() || !self.vm.microtasks.is_empty()
        {
            if self.effect_epoch[effect_lane::ESM] == 0 {
                self.effect_epoch[effect_lane::ESM] = 1;
            }
            self.stage_last_seen[STAGE_ESM][effect_lane::ESM] =
                self.effect_epoch[effect_lane::ESM].saturating_sub(1);
        }
        self.stage_last_seen[STAGE_OBSERVERS] = [0; 6];
        self.stage_run_counts = [0; 5];
        self.invalidate_state_hash();
        let snap = self.agent_snapshot();

        Ok(PageLoadReport {
            url: self.url.clone(),
            epoch: self.epoch,
            sanitize: self.doc.stats,
            scripts_executed,
            fuel_used: self.vm.fuel_used(),
            blocked_traps: self.vm.blocked_traps().to_vec(),
            egress_attempts: self.vm.egress_attempts().to_vec(),
            console_logs: self.vm.console_logs().to_vec(),
            paint_cmd_count: self.layout.paint_cmds.len(),
            agent_node_count: snap.nodes.len(),
            state_sha256: snap.state_sha256,
        })
    }

    pub fn eval_zerojs(&mut self, script: &str) -> Result<JsVal, JsTrap> {
        let res = self.vm.eval_ts_with_doc(script, Some(&mut self.doc)).map(|w| self.vm.word_to_jsval(w));
        self.finish_dom_mutation();
        res
    }

    pub fn fork_cow(&self) -> Self {
        let mut cloned = self.clone();
        cloned.epoch = cloned.epoch.saturating_add(1);
        cloned.invalidate_state_hash();
        cloned
    }

    pub fn url(&self) -> &str { &self.url }
    pub fn epoch(&self) -> u64 { self.epoch }
    pub fn document(&self) -> &Document { &self.doc }
    pub fn document_mut(&mut self) -> &mut Document {
        self.state_hash_dirty.set(true);
        &mut self.doc
    }
    pub fn vm_mut(&mut self) -> &mut RegVm {
        self.state_hash_dirty.set(true);
        &mut self.vm
    }
    pub fn deliver_intersection_observers(&mut self) -> usize {
        let mut bounds = HashMap::new();
        for &(nid, rect) in &self.layout.clip_bounds {
            bounds.entry(nid).or_insert(rect);
        }
        for r in &self.layout.hit_regions {
            bounds.entry(r.node_id).or_insert(RectU32 {
                x: r.x,
                y: r.y,
                w: r.w,
                h: r.h,
            });
        }
        for node in &self.doc.nodes {
            if let Some((x, y, w, h)) = self.layout.bounds_of(node.id) {
                bounds.entry(node.id).or_insert(RectU32 { x, y, w, h });
            }
        }
        self.vm.fuel_limit = self.vm.fuel_used.saturating_add(self.vm.policy.max_fuel);
        let delivered = reg_webapi::deliver_intersection_observers(
            &mut self.vm,
            &mut self.doc,
            &bounds,
            (self.viewport_w, self.viewport_h),
        );
        if delivered > 0 {
            let mut dummy = EventLoopTick::default();
            self.drain_microtasks_or_record("intersection_observer_microtask_trap", &mut dummy);
            self.sync_external_dirty_epochs();
        }
        delivered
    }
    pub fn layout(&self) -> &LayoutScene { &self.layout }
    pub fn console_logs(&self) -> &[String] { self.vm.console_logs() }
    pub fn blocked_traps(&self) -> &[JsTrap] { self.vm.blocked_traps() }
    pub fn egress_attempts(&self) -> &[String] { self.vm.egress_attempts() }
    pub fn fuel_used(&self) -> u64 { self.vm.fuel_used() }
    pub fn heap_objects(&self) -> usize { self.vm.heap_len() }
    pub fn policy(&self) -> &JsPolicy { self.vm.policy() }

    pub fn agent_snapshot(&self) -> AgentSnapshot {
        let mut nodes = Vec::new();
        let mut next_id: u32 = 1;
        for dom_node in &self.doc.nodes {
            let NodeKind::Element(el) = &dom_node.kind else { continue };
            let Some(bounds) = self.layout.bounds_of(dom_node.id) else { continue };
            let Some(role) = classify_agent_role(&self.doc, dom_node.id, el) else { continue };
            let label = compute_label(&self.doc, dom_node.id, el);
            nodes.push(AgentNode {
                action_id: next_id,
                node_id: dom_node.id,
                role,
                dom_id: el.id.clone(),
                label,
                value: el.value.clone(),
                bounds,
            });
            next_id = next_id.saturating_add(1);
        }
        AgentSnapshot {
            url: self.url.clone(),
            epoch: self.epoch,
            nodes,
            state_sha256: self.state_sha256(),
        }
    }

    pub fn set_input_value(&mut self, nid: NodeId, val: &str) -> bool {
        if !self.doc.set_value(nid, val) {
            return false;
        }
        self.relayout_if_dirty();
        self.sync_external_dirty_epochs();
        self.invalidate_state_hash();
        true
    }

    pub fn form_submit_url(&self, trigger_nid: NodeId) -> Option<String> {
        build_form_submit_url(&self.doc, trigger_nid)
    }

    pub fn click_node(&mut self, nid: NodeId) -> Result<ActionReceipt, BrowserError> {
        if self.doc.node(nid).is_none() {
            return Err(BrowserError::UnknownAction(nid as u32));
        }
        Ok(self.dispatch_bubbled(nid, "click"))
    }

    pub fn act(&mut self, action: AgentAction) -> Result<ActionReceipt, BrowserError> {
        let snap = self.agent_snapshot();
        let (target_node, event_name) = match action {
            AgentAction::Click(aid) => {
                let node = snap.nodes.iter().find(|n| n.action_id == aid).ok_or(BrowserError::UnknownAction(aid))?;
                (node.node_id, "click")
            }
            AgentAction::Type { target, text } => {
                let node = snap.nodes.iter().find(|n| n.action_id == target).ok_or(BrowserError::UnknownAction(target))?;
                if node.role != AgentRole::Input {
                    return Err(BrowserError::TargetNotInput(target));
                }
                let _ = self.doc.set_value(node.node_id, &text);
                (node.node_id, "input")
            }
            AgentAction::ClickXY(x, y) => {
                let hit = self.layout.hit_test(x, y).ok_or(BrowserError::HitMiss { x, y })?;
                (hit, "click")
            }
        };
        Ok(self.dispatch_bubbled(target_node, event_name))
    }

    pub fn dispatch_dom_event(
        &mut self,
        target_node: NodeId,
        event_type: &str,
        bubbles: bool,
        composed: bool,
    ) -> Result<EventDispatchResult, BrowserError> {
        if self.doc.node(target_node).is_none() {
            return Err(BrowserError::UnknownAction(target_node as u32));
        }
        self.epoch = self.epoch.saturating_add(1);
        let mut ev = DomEvent::new(event_type, target_node, bubbles, true, composed);
        let result = self.doc.dispatch_event_with(&mut ev, |_e, _tag| {});
        self.relayout_if_dirty();
        self.sync_external_dirty_epochs();
        self.invalidate_state_hash();
        Ok(result)
    }

    fn resolve_listener_fn(vm: &mut RegVm, h: JsWord) -> Option<JsWord> {
        let Some(sid) = h.as_str_id() else { return Some(h); };
        let sym = vm.syms.intern(&vm.strings.get(sid as usize).cloned().unwrap_or_default());
        vm.globals.get(&sym).copied()
    }

    fn sync_timer_deadlines(&mut self, now_ms: u64) {
        self.timer_due_ms
            .retain(|seq, _| self.vm.timers.iter().any(|t| t.seq == *seq));
        for t in &self.vm.timers {
            self.timer_due_ms
                .entry(t.seq)
                .or_insert_with(|| now_ms.saturating_add(t.delay_ms));
        }
    }

    fn drain_microtasks_counted(
        &mut self,
        tick: &mut EventLoopTick,
    ) -> Result<(), JsTrap> {
        for _ in 0..MAX_MICROTASK_DRAIN {
            if let Some(task) = self.vm.microtasks.pop_front() {
                tick.microtasks_run = tick.microtasks_run.saturating_add(1);
                self.vm.fuel_used = self.vm.fuel_used.saturating_add(1);
                if self.vm.fuel_used >= self.vm.policy.max_fuel {
                    self.vm.microtasks.clear();
                    return Err(JsTrap::FuelExhausted);
                }
                if let Some(cb) = task.cb {
                    self.vm.last_exc = JsWord::UNDEFINED;
                    match self.vm.call_word(cb, JsWord::UNDEFINED, &[task.arg], Some(&mut self.doc)) {
                        Ok(v) => {
                            if let Some(tp) = task.target_prom {
                                self.vm.settle_promise(tp, false, v)?;
                            }
                        }
                        Err(t) if is_catchable(&t) => {
                            let Some(tp) = task.target_prom else { return Err(t); };
                            let ew = if self.vm.last_exc != JsWord::UNDEFINED {
                                self.vm.last_exc
                            } else {
                                self.vm.alloc_str(format!("{t:?}"))
                            };
                            self.vm.settle_promise(tp, true, ew)?;
                        }
                        Err(t) => return Err(t),
                    }
                } else if let Some(tp) = task.target_prom {
                    self.vm.settle_promise(tp, task.is_reject, task.arg)?;
                }
            } else {
                let stats = reg_webapi::flush_microtask_observers_counted(&mut self.vm, Some(&mut self.doc))?;
                tick.mutations_delivered = tick.mutations_delivered.saturating_add(stats.mutations);
                tick.custom_element_reactions = tick.custom_element_reactions.saturating_add(stats.ce_reactions);
                let mut legacy_ran = false;
                if self.doc.mutation_observers.has_pending_records() && !self.mutation_callbacks.is_empty() {
                    for (obs_id, recs) in self.doc.mutation_observers.drain_pending_batches() {
                        if let Some(&cb) = self.mutation_callbacks.get(&obs_id) {
                            legacy_ran = true;
                            tick.mutations_delivered = tick.mutations_delivered.saturating_add(recs.len());
                            self.vm.call_word(
                                cb,
                                JsWord::UNDEFINED,
                                &[JsWord::from_int(recs.len() as i32)],
                                Some(&mut self.doc),
                            )?;
                        }
                    }
                }
                if self.vm.microtasks.is_empty() && !legacy_ran && stats.mutations == 0 && stats.ce_reactions == 0 {
                    return Ok(());
                }
            }
        }
        if !self.vm.microtasks.is_empty() || self.doc.mutation_observers.has_pending_records() {
            self.vm.microtasks.clear();
            return Err(JsTrap::FuelExhausted);
        }
        Ok(())
    }

    pub fn tick_event_loop(
        &mut self,
        now_ms: u64,
        viewport_w: f32,
        viewport_h: f32,
        budget_us: u64,
    ) -> EventLoopTick {
        self.last_dirty_rect = None;
        self.tick_full_relayout = false;
        let now = self.last_tick_now_ms.max(now_ms);
        self.last_tick_now_ms = now;
        if viewport_w > 0.0 && viewport_h > 0.0 {
            let vw = viewport_w as u32;
            let vh = viewport_h as u32;
            if vw != self.viewport_w || vh != self.viewport_h {
                self.viewport_w = vw;
                self.viewport_h = vh;
                self.sync_vm_runtime_flags();
                let _ = reg_webapi::update_media_query_lists(&mut self.vm, Some(&mut self.doc));
                self.relayout();
            }
        }
        let dirty_before = self.doc.dirty_gen;
        let start = Instant::now();
        let mut tick = EventLoopTick::default();
        self.vm.fuel_limit = self.vm.fuel_used.saturating_add(self.vm.policy.max_fuel);
        self.drain_microtasks_or_record("tick_microtask_trap", &mut tick);
        if !self.dom_content_loaded_fired {
            self.dom_content_loaded_fired = true;
            self.vm.doc_ready_state = "interactive";
            self.fire_document_lifecycle_event(
                "readystatechange",
                HostBuiltin::Document,
                Some("onreadystatechange"),
                &mut tick,
            );
            self.fire_document_lifecycle_event(
                "DOMContentLoaded",
                HostBuiltin::Document,
                None,
                &mut tick,
            );
        }
        self.deliver_pending_script_chunks(start, budget_us, &mut tick);

        for _ in 0..MAX_MICROTASK_DRAIN {
            if budget_us > 0 && tick.tasks_ran > 0 && start.elapsed().as_micros() >= u128::from(budget_us) {
                break;
            }
            self.sync_timer_deadlines(now);
            let best = self
                .vm
                .timers
                .iter()
                .enumerate()
                .filter_map(|(idx, t)| {
                    let due = self.timer_due_ms.get(&t.seq).copied().unwrap_or(now);
                    (due <= now).then_some((idx, due, t.seq))
                })
                .min_by_key(|&(_, due, seq)| (due, seq));
            let Some((idx, _, _)) = best else { break };
            let timer = self.vm.timers.remove(idx);
            self.timer_due_ms.remove(&timer.seq);
            let t_args = self.vm.timer_args.remove(&timer.seq).unwrap_or_default();
            tick.tasks_ran = tick.tasks_ran.saturating_add(1);
            if reg_webapi::is_raf_timer(&self.vm, timer.cb) {
                tick.raf_run = tick.raf_run.saturating_add(1);
            }
            self.vm.fuel_limit = self.vm.fuel_used.saturating_add(self.vm.policy.max_fuel);
            if let Err(trap) = self.vm.call_word(timer.cb, JsWord::UNDEFINED, &t_args, Some(&mut self.doc)) {
                self.hydration_faults.push(format!("tick_timer_trap:{trap:?}"));
                self.vm.blocked_traps.push(trap);
            }
            self.drain_microtasks_or_record("tick_post_timer_microtask_trap", &mut tick);
            self.deliver_pending_script_chunks(start, budget_us, &mut tick);
        }

        if !self.window_load_fired && self.pending_script_waiters.is_empty() {
            self.window_load_fired = true;
            self.vm.doc_ready_state = "complete";
            self.fire_document_lifecycle_event(
                "readystatechange",
                HostBuiltin::Document,
                Some("onreadystatechange"),
                &mut tick,
            );
            self.fire_document_lifecycle_event(
                "load",
                HostBuiltin::Window,
                Some("onload"),
                &mut tick,
            );
            self.deliver_pending_script_chunks(start, budget_us, &mut tick);
        }

        if self.dispatch_dynamic_stylesheet_loads() > 0 {
            self.drain_microtasks_or_record("tick_stylesheet_microtask_trap", &mut tick);
        }
        self.relayout_if_dirty();
        match reg_webapi::evaluate_viewport_observers(
            &mut self.vm,
            &mut self.doc,
            &self.layout,
            viewport_w,
            viewport_h,
        ) {
            Ok((int_cnt, res_cnt)) => {
                self.stage_last_seen[STAGE_OBSERVERS][effect_lane::LAYOUT] =
                    self.effect_epoch[effect_lane::LAYOUT];
                tick.intersections_delivered = tick.intersections_delivered.saturating_add(int_cnt);
                tick.resizes_delivered = tick.resizes_delivered.saturating_add(res_cnt);
                if int_cnt > 0 || res_cnt > 0 {
                    self.drain_microtasks_or_record("tick_observer_microtask_trap", &mut tick);
                    self.relayout_if_dirty();
                }
            }
            Err(trap) => {
                self.hydration_faults.push(format!("tick_observer_trap:{trap:?}"));
                self.vm.blocked_traps.push(trap);
            }
        }
        let (esm_dirty, _) = self.drain_and_settle_esm("tick_esm", Some(&mut tick));
        if esm_dirty {
            self.effect_epoch[effect_lane::ESM] =
                self.effect_epoch[effect_lane::ESM].saturating_add(1);
            self.relayout_if_dirty();
        }
        self.sync_external_dirty_epochs();
        for stage in [STAGE_ESM, STAGE_STYLE, STAGE_LAYOUT, STAGE_PAINT] {
            self.sync_stage_seen(stage, stage_read_mask(stage));
        }
        if !self.vm.pending_dynamic_imports.is_empty()
            || !self.vm.microtasks.is_empty()
            || self.doc.mutation_observers.has_pending_records()
            || (self.script_loader.is_some() && !self.module_graph.pending_queue.is_empty())
        {
            if self.effect_epoch[effect_lane::ESM] == 0 {
                self.effect_epoch[effect_lane::ESM] = 1;
            }
            self.stage_last_seen[STAGE_ESM][effect_lane::ESM] =
                self.effect_epoch[effect_lane::ESM].saturating_sub(1);
        }

        self.sync_timer_deadlines(now);
        tick.timers_pending = self.vm.timers.len();
        tick.next_timer_ms = self
            .vm
            .timers
            .iter()
            .filter_map(|t| self.timer_due_ms.get(&t.seq).copied())
            .min()
            .map(|due| due.saturating_sub(now));
        tick.dom_dirty = self.doc.dirty_gen != dirty_before;
        if tick.dom_dirty || tick.tasks_ran > 0 || tick.microtasks_run > 0 {
            self.invalidate_state_hash();
        }
        if !self.tick_full_relayout {
            if let Some([x, y, w, h]) = self.last_dirty_rect {
                tick.dirty_rect_x = x;
                tick.dirty_rect_y = y;
                tick.dirty_rect_w = w;
                tick.dirty_rect_h = h;
            }
        }
        tick
    }

    fn step_turn(&mut self) -> Result<(), JsTrap> {
        let mut dummy = EventLoopTick::default();
        self.drain_microtasks_counted(&mut dummy)
    }

    fn dispatch_bubbled(&mut self, target_node: NodeId, event_name: &str) -> ActionReceipt {
        self.epoch = self.epoch.saturating_add(1);
        let (mut handlers_fired, low, mut trapped) = (0usize, event_name.to_ascii_lowercase(), false);
        let mut stages: Vec<(NodeId, &str)> = composed_event_path(&self.doc, target_node, true).into_iter().map(|(n, _)| (n, low.as_str())).collect();
        if low == "input" { stages.push((target_node, "change")); }
        'outer: for (nid, ev) in stages {
            let elem = JsWord::from_elem_id(nid as u32);
            let cbs: Vec<JsWord> = self.vm.listeners.iter().filter(|b| b.node_id == nid && b.event == ev).map(|b| b.handler).collect();
            for h in cbs {
                if let Some(fn_w) = Self::resolve_listener_fn(&mut self.vm, h) {
                    if let Err(trap) = self.vm.call_word(fn_w, elem, &[elem], Some(&mut self.doc)) {
                        self.vm.blocked_traps.push(trap); trapped = true; break 'outer;
                    }
                    handlers_fired = handlers_fired.saturating_add(1);
                }
            }
        }
        if !trapped { if let Err(trap) = self.step_turn() { self.vm.microtasks.clear(); self.vm.blocked_traps.push(trap); } }
        else { self.vm.microtasks.clear(); }
        let was_dirty = self.doc.dirty_gen != self.last_layout_dirty_gen
            || self.doc.layout_dirty_gen != self.last_layout_gen
            || self.doc.paint_dirty_gen != self.last_paint_gen
            || reg_webapi::has_dirty_css_styles(&self.vm)
            || !self.vm.requested_modules.is_empty();
        if was_dirty {
            self.relayout_if_dirty();
            self.sync_external_dirty_epochs();
        }
        self.invalidate_state_hash();

        ActionReceipt {
            epoch: self.epoch,
            target_node,
            handlers_fired,
            console_logs: self.vm.console_logs().to_vec(),
            blocked_traps: self.vm.blocked_traps().to_vec(),
            egress_attempts: self.vm.egress_attempts().to_vec(),
            state_sha256: self.state_sha256(),
        }
    }

    fn invalidate_state_hash(&self) {
        self.state_hash_dirty.set(true);
    }

    pub fn state_sha256(&self) -> [u8; 32] {
        if self.state_hash_dirty.get() {
            let digest = hash_tab_state(
                &self.url,
                self.epoch,
                &self.doc,
                self.vm.console_logs(),
                self.vm.blocked_traps(),
            );
            self.state_sha256.set(digest);
            self.state_hash_dirty.set(false);
        }
        self.state_sha256.get()
    }
}

fn patch_text_run(
    paint_cmds: &mut [PaintCmd],
    cmd_idx: usize,
    new_text: &str,
    st: &StyleV2,
    dirty_rect: &mut Option<[i32; 4]>,
) -> bool {
    let Some(PaintCmd::TextRun { x, y, text, font_size, bold, .. }) = paint_cmds.get_mut(cmd_idx)
    else {
        return false;
    };
    if new_text.contains('\r') || new_text.contains('\t') || new_text.contains('\n') {
        return false;
    }
    if !st.preserve_newlines
        && (new_text.starts_with(char::is_whitespace)
            || new_text.ends_with(char::is_whitespace)
            || new_text.contains("  "))
    {
        return false;
    }
    if st.overflow_hidden && st.text_ellipsis {
        return false;
    }
    if text.chars().count() != new_text.chars().count() {
        return false;
    }
    let old_w = text_width_px_styled(text, *font_size, *bold, st.font_mono);
    let new_w = text_width_px_styled(new_text, *font_size, *bold, st.font_mono);
    if old_w != new_w {
        return false;
    }
    if text != new_text {
        text.clear();
        text.push_str(new_text);
    }
    union_dirty_rect(
        dirty_rect,
        [
            *x as i32,
            *y as i32,
            new_w.max(1) as i32,
            st.line_height.max(*font_size).max(1) as i32,
        ],
    );
    true
}

fn parse_inline_simple_color(
    inline_style: &str,
    prop: &str,
) -> Result<Option<crate::css_layout::ColorRgba>, ()> {
    let Some((_, _, vs, ve)) = find_inline_decl_span(inline_style, prop) else {
        return Ok(None);
    };
    let raw = inline_style.get(vs..ve).unwrap_or("").trim();
    if raw.is_empty() {
        return Err(());
    }
    let low = raw.to_ascii_lowercase();
    if low.ends_with("!important") || low.contains("var(") {
        return Err(());
    }
    parse_color(&low).map(Some).ok_or(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::css_layout::PaintCmd;
    use std::time::Instant;

    #[test]
    fn microtask_repaint_observer_and_clean_fast_path() {
        let html = concat!(
            r#"<button id="btn">Go</button><button id="noop">Noop</button><p id="out">Before</p><script>"#,
            r#"var obs_seen=0;function onMut(n){obs_seen=obs_seen+n;}"#,
            r#"document.getElementById("btn").addEventListener("click",()=>{Promise.resolve().then(()=>{document.getElementById("out").textContent="After";});});"#,
            r#"document.getElementById("noop").addEventListener("click",()=>{});</script>"#,
        );
        let mut tab = BrowserTab::new(640, 480);
        tab.load_page("https://ex.test/", html, "", JsPolicy::default()).unwrap();
        let out_id = tab.document().get_element_by_id("out").unwrap();
        let init = MutationObserverInit {
            child_list: true, attributes: false, character_data: true, subtree: true,
            attribute_old_value: false, character_data_old_value: false, attribute_filter: Vec::new(),
        };
        tab.register_mutation_observer_handler(out_id, init, "onMut").unwrap();
        let pre_click_paint = tab.layout().paint_cmds.clone();
        let btn_aid = tab.agent_snapshot().nodes.iter().find(|n| n.label == "Go").unwrap().action_id;
        tab.act(AgentAction::Click(btn_aid)).unwrap();
        let post_click_paint = tab.layout().paint_cmds.clone();
        assert_ne!(pre_click_paint, post_click_paint);
        assert!(post_click_paint.iter().any(|c| matches!(c, PaintCmd::TextRun { text, .. } if text.contains("After"))));
        assert!(matches!(tab.eval_zerojs("obs_seen").unwrap(), JsVal::Num(n) if n >= 1.0));
        let noop_id = tab.document().get_element_by_id("noop").unwrap();
        let gen_before = tab.document().dirty_gen;
        let _ = tab.dispatch_bubbled(noop_id, "click");
        let t0 = Instant::now();
        let _ = tab.dispatch_bubbled(noop_id, "click");
        let elapsed_us = t0.elapsed().as_micros();
        assert_eq!((tab.document().dirty_gen, tab.layout_dirty_gen()), (gen_before, gen_before));
        assert!(elapsed_us < 40, "clean event took {elapsed_us} us");
    }

    #[test]
    fn self_requeuing_microtask_traps_fuel_exhausted() {
        let html = r#"<button id="btn">Spin</button><script>function spin(){Promise.resolve().then(spin);}document.getElementById("btn").addEventListener("click",spin);</script>"#;
        let mut tab = BrowserTab::new(320, 240);
        let policy = JsPolicy { max_fuel: 1_000_000, max_heap_objects: 16_384, ..JsPolicy::default() };
        tab.load_page("https://ex.test/", html, "", policy).unwrap();
        let receipt = tab.dispatch_bubbled(tab.document().get_element_by_id("btn").unwrap(), "click");
        assert!(receipt.blocked_traps.contains(&JsTrap::FuelExhausted), "traps={:?}", receipt.blocked_traps);
        assert!(tab.vm.microtasks.is_empty());
    }

    #[test]
    fn match_subtree_and_inline_event_props() {
        let mut doc = parse_html5(r#"<div id="box"><span class="a b">1</span><span class="a">2</span></div>"#);
        let box_id = doc.get_element_by_id("box").unwrap();
        assert!(doc.query_selector_in(box_id, ".a").is_some());
        assert_eq!((doc.query_selector_all_in(box_id, "span").len(), doc.get_elements_by_tag_name("SPAN").len(), doc.get_elements_by_class_name("a b").len()), (2, 2, 1));
        let mut vm = RegVm::new(JsPolicy::default());
        vm.eval_ts_with_doc("document.getElementById('box').onload = 'init';", Some(&mut doc)).unwrap();
        assert!(doc.event_listeners.iter().any(|l| l.node_id == box_id && l.event_type == "load" && l.handler_tag == "prop:init"));
        vm.eval_ts_with_doc("document.getElementById('box').onclick = null;", Some(&mut doc)).unwrap();
        assert!(!doc.event_listeners.iter().any(|l| l.node_id == box_id && l.event_type == "click"));
        assert!(doc.set_inline_event_handler(box_id, "oninput", Some("on_in")) && !doc.set_inline_event_handler(box_id, "bad", Some("x")));
    }

    #[test]
    fn rfc_script_url_resolution_and_data_js_airlock() {
        assert_eq!(
            resolve_script_url("https://blindlabs.ai/developers/", "./studio.bundle.js"),
            "https://blindlabs.ai/developers/studio.bundle.js"
        );
        assert_eq!(
            resolve_script_url("https://blindlabs.ai/developers/index.html", "./studio.bundle.js"),
            "https://blindlabs.ai/developers/studio.bundle.js"
        );
        assert_eq!(
            resolve_script_url("https://blindlabs.ai/developers/", "../escape.js"),
            "https://blindlabs.ai/developers/../escape.js"
        );
        let fb_data = "data:application/x-javascript; charset=utf-8;base64,dmFyIGExID0gMzs=";
        assert_eq!(resolve_script_url("https://www.facebook.com/", fb_data), fb_data);
        assert_eq!(resolve_script_url("https://ex.test/", "javascript:alert(1)"), "javascript:alert(1)");

        assert_eq!(decode_data_js_url(fb_data).unwrap(), Some("var a1 = 3;".to_string()));
        assert_eq!(
            decode_data_js_url("data:text/javascript,var%20a2%20%3D%204%3B").unwrap(),
            Some("var a2 = 4;".to_string())
        );
        assert_eq!(decode_data_js_url("https://blindlabs.ai/developers/studio.bundle.js").unwrap(), None);
        for bad in [
            "data:text/html,<script>1</script>",
            "data:application/json,{}",
            "data:image/svg+xml,<svg/>",
        ] {
            assert!(matches!(decode_data_js_url(bad), Err(JsTrap::EgressBlocked(_))), "must block {bad}");
        }
        assert!(matches!(
            check_url_hygiene(&resolve_script_url("https://ex.test/", "javascript:alert(1)")),
            Err(JsTrap::EgressBlocked(_))
        ));

        let html = concat!(
            r#"<script src="data:application/x-javascript; charset=utf-8;base64,dmFyIGExID0gMzs="></script>"#,
            r#"<script src="data:text/javascript,var%20a2%20%3D%204%3B"></script>"#,
            r#"<script src="data:text/html,%3Cb%3Ex%3C%2Fb%3E"></script>"#,
            r#"<script src="data:application/json,%7B%7D"></script>"#,
            r#"<script src="javascript:alert(1)"></script>"#,
            r#"<script src="../escape.js"></script>"#,
        );
        let mut tab = BrowserTab::new(640, 480);
        tab.set_script_loader(FetchHook::new(|u| Err(format!("net_denied:{u}"))));
        tab.set_max_data_scripts(Some(1));
        let report = tab
            .load_page("https://blindlabs.ai/developers/", html, "", JsPolicy::default())
            .expect("load page");
        assert_eq!(report.scripts_executed, 1);
        assert!(matches!(tab.eval_zerojs("a1"), Ok(JsVal::Num(n)) if (n - 3.0).abs() < 1e-9));
        assert!(matches!(tab.eval_zerojs("typeof a2"), Ok(JsVal::Str(ref s)) if s == "undefined"));
        assert!(!report.egress_attempts.iter().any(|u| u.starts_with("data:")));
        assert_eq!(report.sanitize.stripped_urls, 2);
        assert_eq!(
            report.blocked_traps.iter().filter(|t| matches!(t, JsTrap::EgressBlocked(_))).count(),
            2
        );

        let data_only = concat!(
            r#"<script src="data:application/x-javascript; charset=utf-8;base64,dmFyIGExID0gMzs="></script>"#,
            r#"<script src="data:text/javascript,var%20a2%20%3D%204%3B"></script>"#,
        );
        tab.set_max_data_scripts(None);
        let rep2 = tab
            .load_page("https://blindlabs.ai/developers/", data_only, "", JsPolicy::default())
            .expect("load data only");
        assert_eq!(rep2.scripts_executed, 2);
        assert!(rep2.egress_attempts.is_empty());
        assert!(rep2.blocked_traps.is_empty());
        assert!(matches!(tab.eval_zerojs("a1 + a2"), Ok(JsVal::Num(n)) if (n - 7.0).abs() < 1e-9));

        // Path smuggling strictly checks path (before ? / #), never opaque query/fragment tokens
        assert!(!url_has_path_smuggling("/async/hpba?yv=3&vet=2ahUKEwi...Ak..i#frag..1"));
        assert!(url_has_path_smuggling("../escape.js"));
        assert!(url_has_path_smuggling("/a/../b?ok=1"));
        assert!(url_has_path_smuggling("/a/%2e%2e/b?ok=1"));
        assert!(url_has_path_smuggling("/a/%2E%2E/b"));
        let mut net_cap = crate::zero_js_dom::NetCapability::default();
        net_cap.allowed_hosts.push("www.google.com".to_string());
        assert!(check_egress_url("https://www.google.com/async/hpba?yv=3&vet=...Ak..i", &net_cap).is_ok());
        assert_eq!(
            check_egress_url("https://www.google.com/a/../b?ok=1", &net_cap),
            Ok("https://www.google.com/b?ok=1".to_string())
        );
        assert!(matches!(
            check_egress_url("https://www.google.com/../../etc/passwd", &net_cap),
            Err(JsTrap::EgressBlocked(_))
        ));
        assert!(matches!(
            check_egress_url("https://www.google.com/a/%2e%2e/b?ok=1", &net_cap),
            Err(JsTrap::EgressBlocked(_))
        ));
    }
}
