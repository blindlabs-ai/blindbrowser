//! Naturally agentic BrowserTab with ZeroJS execution and CoW speculative forking.

pub use crate::agent_types::{
    ActionReceipt, AgentAction, AgentNode, AgentRole, AgentSnapshot, BrowserError, EventLoopTick,
    MediaChunk, PageLoadReport, PendingFetchReq, PendingScriptChunk,
};
use crate::agent_types::{classify_agent_role, compute_label, hash_tab_state};
use crate::constants::codec_util::{decode_base64_bounded, decode_percent_bounded};
use crate::constants::dom_css::DATA_JS_MIME_TYPES;
use crate::constants::vm_sentinels::{
    KEY_ASYNC_FETCH_FLAG, KEY_COOP_LOOP_FLAG, MAX_DATA_JS_BYTES, MAX_DYNAMIC_SCRIPT_CHUNKS,
    MAX_MICROTASK_DRAIN,
};
use crate::css_grid_table::layout_document_v2;
use crate::css_layout::LayoutScene;
use crate::css_selectors::MediaEnv;
use crate::html5_forms::form_submit_url as build_form_submit_url;
use crate::html5_tree::parse_html5;
use crate::html_dom::{
    composed_event_path, Document, DomEvent, EventDispatchResult, MutationObserverInit, NodeId,
    NodeKind, ObserverId, ScriptTag,
};
use crate::nanbox::{HostBuiltin, JsWord};
use crate::reg_intrinsics::reg_webapi;
use crate::reg_intrinsics_std::check_url_hygiene;
use crate::reg_vm::{is_catchable, FetchHook, RegVm};
use crate::zero_js_ast::JsTrap;
use crate::zero_js_dom::{check_egress_url, url_has_path_smuggling, JsPolicy, JsVal};
use std::collections::BTreeMap;
use std::time::Instant;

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
    last_layout_dirty_gen: u64,
    mutation_callbacks: BTreeMap<ObserverId, JsWord>,
    fixtures: BTreeMap<String, String>,
    fetch_hook: Option<FetchHook>,
    script_loader: Option<FetchHook>,
    max_data_scripts: Option<usize>,
    async_fetch_enabled: bool,
    cooperative_event_loop: bool,
    timer_due_ms: BTreeMap<u64, u64>,
    last_tick_now_ms: u64,
    dom_content_loaded_fired: bool,
    window_load_fired: bool,
    pending_script_waiters: BTreeMap<u64, (NodeId, String)>,
    hydration_faults: Vec<String>,
    state_sha256: [u8; 32],
}

impl BrowserTab {
    pub fn new(viewport_w: u32, viewport_h: u32) -> Self {
        let mut doc = Document::empty();
        doc.allow_dynamic_style = true;
        doc.allow_airlocked_script_src = true;
        let layout = layout_document_v2(&doc, "", &MediaEnv::new(viewport_w, viewport_h));
        let last_layout_dirty_gen = doc.dirty_gen;
        let vm = RegVm::new(JsPolicy::default());
        let mut tab = Self {
            url: "about:blank".to_string(),
            epoch: 0,
            viewport_w,
            viewport_h,
            stylesheet: String::new(),
            doc,
            vm,
            layout,
            last_layout_dirty_gen,
            mutation_callbacks: BTreeMap::new(),
            fixtures: BTreeMap::new(),
            fetch_hook: None,
            script_loader: None,
            max_data_scripts: None,
            async_fetch_enabled: false,
            cooperative_event_loop: false,
            timer_due_ms: BTreeMap::new(),
            last_tick_now_ms: 0,
            dom_content_loaded_fired: false,
            window_load_fired: false,
            pending_script_waiters: BTreeMap::new(),
            hydration_faults: Vec::new(),
            state_sha256: [0u8; 32],
        };
        tab.recompute_state_hash();
        tab
    }

    fn sync_vm_runtime_flags(&mut self) {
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
        self.sync_timer_deadlines(self.last_tick_now_ms);
        self.relayout_if_dirty();
        self.recompute_state_hash();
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
        check_url_hygiene(resolved).and_then(|clean| {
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
        self.vm.fuel_limit = self.vm.fuel_used.saturating_add(self.vm.policy.max_fuel);
        if let Err(trap) = self.vm.eval_ts_with_doc(source, Some(&mut self.doc)) {
            self.hydration_faults
                .push(format!("script_chunk_eval_trap:{id}:{label}:{trap:?}"));
            self.vm.blocked_traps.push(trap);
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
        self.sync_timer_deadlines(self.last_tick_now_ms);
        self.relayout_if_dirty();
        self.recompute_state_hash();
    }

    pub fn execute_external_script(&mut self, url: &str, source: &str) -> Result<(), String> {
        let resolved = resolve_script_url(&self.url, url);
        let clean = match self.gate_external_script_url(url, &resolved) {
            Ok(c) => c,
            Err(trap) => {
                let msg = format!("external_script_blocked:{url}:{trap:?}");
                self.hydration_faults.push(msg.clone());
                self.vm.blocked_traps.push(trap);
                return Err(msg);
            }
        };
        let res = self.vm.eval_ts_with_doc(source, Some(&mut self.doc));
        self.relayout_if_dirty();
        self.recompute_state_hash();
        match res {
            Ok(_) => Ok(()),
            Err(trap) => {
                let msg = format!("external_script_trap:{clean}:{trap:?}");
                self.hydration_faults.push(msg.clone());
                Err(msg)
            }
        }
    }

    fn relayout(&mut self) {
        let env = MediaEnv::new(self.viewport_w, self.viewport_h);
        self.layout = layout_document_v2(&self.doc, &self.stylesheet, &env);
        self.last_layout_dirty_gen = self.doc.dirty_gen;
    }

    fn relayout_if_dirty(&mut self) {
        let _ = reg_webapi::sync_dirty_css_styles(&mut self.vm, &mut self.doc);
        if self.doc.dirty_gen != self.last_layout_dirty_gen {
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

    pub fn set_viewport(&mut self, viewport_w: u32, viewport_h: u32) {
        self.viewport_w = viewport_w;
        self.viewport_h = viewport_h;
        self.relayout();
        self.recompute_state_hash();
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
        self.mutation_callbacks.clear();
        self.timer_due_ms.clear();
        self.last_tick_now_ms = 0;
        self.dom_content_loaded_fired = false;
        self.window_load_fired = false;
        self.pending_script_waiters.clear();
        self.hydration_faults.clear();
        self.vm = RegVm::new(policy);
        self.vm.set_page_url(url);
        self.sync_vm_runtime_flags();
        self.vm.set_fetch_hook(self.fetch_hook.clone());
        for (k, v) in &self.fixtures {
            self.vm.register_fetch_fixture(k, v);
        }

        let tags = self.doc.script_tags.clone();
        let mut scripts_executed: usize = 0;
        let mut data_scripts_seen: usize = 0;
        for tag in &tags {
            match tag {
                ScriptTag::Inline(src) => {
                    if self.vm.eval_ts_with_doc(src, Some(&mut self.doc)).is_ok() {
                        scripts_executed = scripts_executed.saturating_add(1);
                    }
                }
                ScriptTag::External(src_url) => {
                    let resolved = resolve_script_url(url, src_url);
                    if resolved.get(..5).is_some_and(|p| p.eq_ignore_ascii_case("data:")) {
                        match decode_data_js_url(&resolved) {
                            Ok(Some(js)) => {
                                if self.max_data_scripts.is_some_and(|cap| data_scripts_seen >= cap) {
                                    continue;
                                }
                                data_scripts_seen = data_scripts_seen.saturating_add(1);
                                if self.vm.eval_ts_with_doc(&js, Some(&mut self.doc)).is_ok() {
                                    scripts_executed = scripts_executed.saturating_add(1);
                                }
                            }
                            Ok(None) => {}
                            Err(trap) => {
                                self.vm.blocked_traps.push(trap);
                            }
                        }
                        continue;
                    }
                    let Some(loader) = self.script_loader.as_ref().or(self.fetch_hook.as_ref()).cloned() else {
                        continue;
                    };
                    match self.gate_external_script_url(src_url, &resolved) {
                        Ok(clean) => {
                            if let Ok(js) = (loader.0)(&clean) {
                                if self.vm.eval_ts_with_doc(&js, Some(&mut self.doc)).is_ok() {
                                    scripts_executed = scripts_executed.saturating_add(1);
                                }
                            }
                        }
                        Err(trap) => {
                            self.vm.blocked_traps.push(trap);
                        }
                    }
                }
            }
        }

        self.sync_timer_deadlines(self.last_tick_now_ms);
        self.relayout();
        self.recompute_state_hash();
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
            state_sha256: self.state_sha256,
        })
    }

    pub fn eval_zerojs(&mut self, script: &str) -> Result<JsVal, JsTrap> {
        let res = self.vm.eval_ts_with_doc(script, Some(&mut self.doc)).map(|w| self.vm.word_to_jsval(w));
        self.sync_timer_deadlines(self.last_tick_now_ms);
        self.relayout_if_dirty();
        self.recompute_state_hash();
        res
    }

    pub fn fork_cow(&self) -> Self {
        let mut cloned = self.clone();
        cloned.epoch = cloned.epoch.saturating_add(1);
        cloned.recompute_state_hash();
        cloned
    }

    pub fn url(&self) -> &str { &self.url }
    pub fn epoch(&self) -> u64 { self.epoch }
    pub fn document(&self) -> &Document { &self.doc }
    pub fn document_mut(&mut self) -> &mut Document { &mut self.doc }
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
            state_sha256: self.state_sha256,
        }
    }

    pub fn set_input_value(&mut self, nid: NodeId, val: &str) -> bool {
        if !self.doc.set_value(nid, val) {
            return false;
        }
        self.relayout_if_dirty();
        self.recompute_state_hash();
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
        self.recompute_state_hash();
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
        let now = self.last_tick_now_ms.max(now_ms);
        self.last_tick_now_ms = now;
        if viewport_w > 0.0 && viewport_h > 0.0 {
            let vw = viewport_w as u32;
            let vh = viewport_h as u32;
            if vw != self.viewport_w || vh != self.viewport_h {
                self.viewport_w = vw;
                self.viewport_h = vh;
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
            self.fire_document_lifecycle_event(
                "load",
                HostBuiltin::Window,
                Some("onload"),
                &mut tick,
            );
            self.deliver_pending_script_chunks(start, budget_us, &mut tick);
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
        if tick.dom_dirty {
            self.recompute_state_hash();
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
        self.relayout_if_dirty();
        self.recompute_state_hash();

        ActionReceipt {
            epoch: self.epoch,
            target_node,
            handlers_fired,
            console_logs: self.vm.console_logs().to_vec(),
            blocked_traps: self.vm.blocked_traps().to_vec(),
            egress_attempts: self.vm.egress_attempts().to_vec(),
            state_sha256: self.state_sha256,
        }
    }

    fn recompute_state_hash(&mut self) {
        self.state_sha256 = hash_tab_state(
            &self.url,
            self.epoch,
            &self.doc,
            self.vm.console_logs(),
            self.vm.blocked_traps(),
        );
    }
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
        assert!(matches!(
            check_egress_url("https://www.google.com/a/../b?ok=1", &net_cap),
            Err(JsTrap::EgressBlocked(_))
        ));
    }
}
