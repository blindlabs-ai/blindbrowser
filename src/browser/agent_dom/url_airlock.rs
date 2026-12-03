//! URL resolution, data: JS airlock, fetch fixtures, and dynamic script chunk execution.

use super::super::canonical_url::{has_uri_scheme, CanonicalHttpUrl};
use super::BrowserTab;
use crate::agent_types::{MediaChunk, PendingFetchReq, PendingScriptChunk};
use crate::constants::codec_util::{decode_base64_bounded, decode_percent_bounded};
use crate::constants::dom_css::DATA_JS_MIME_TYPES;
use crate::constants::vm_sentinels::{MAX_DATA_JS_BYTES, MAX_DYNAMIC_SCRIPT_CHUNKS};
use crate::html_dom::{Document, NodeId, NodeKind};
use crate::nanbox::JsWord;
use crate::reg_intrinsics::reg_webapi;
use crate::reg_vm::FetchHook;
use crate::zero_js_ast::JsTrap;
use crate::zero_js_dom::check_egress_url;
use std::time::Instant;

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

/// Resolve the WHATWG HTML Section 4.2.3 document base URL: the first `<base>`
/// element in tree order (not inside an inert `<template>`) with an `href`
/// attribute resolved against `doc_url`, or `doc_url` if none is valid.
pub fn resolve_document_base_url(doc: &Document, doc_url: &str) -> String {
    let mut stack = vec![doc.root];
    let mut visited = 0usize;
    let max_nodes = doc.nodes.len();
    while let Some(nid) = stack.pop() {
        if visited >= max_nodes {
            break;
        }
        visited = visited.saturating_add(1);
        let Some(node) = doc.node(nid) else {
            continue;
        };
        if doc.is_in_inert_template(nid) {
            continue;
        }
        if let NodeKind::Element(ref el) = node.kind {
            if el.tag == "base" {
                if let Some(href) = doc.get_attr(nid, "href") {
                    if let Ok(canon) = CanonicalHttpUrl::resolve(doc_url, href) {
                        return canon.into_string();
                    }
                    return doc_url.to_string();
                }
            }
        }
        for &cid in node.children.iter().rev() {
            stack.push(cid);
        }
    }
    doc_url.to_string()
}

pub(super) fn is_html_script_fallback(source: &str) -> bool {
    let trimmed = source
        .trim_start_matches(|c: char| c == '\u{feff}' || c.is_ascii_whitespace());
    let has_prefix = |prefix: &str| -> bool {
        trimmed
            .get(..prefix.len())
            .is_some_and(|p| p.eq_ignore_ascii_case(prefix))
            && trimmed
                .as_bytes()
                .get(prefix.len())
                .is_none_or(|b| b.is_ascii_whitespace() || matches!(*b, b'>' | b'/'))
    };
    has_prefix("<!doctype") || has_prefix("<html")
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

impl BrowserTab {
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
            self.hydration_faults
                .push(format!("resolve_fetch_microtask_trap:{id}:{trap:?}"));
            self.vm.microtasks.clear();
            self.vm.blocked_traps.push(trap);
        }
        self.finish_dom_mutation();
    }

    pub fn take_media_append_chunks(&mut self) -> Vec<MediaChunk> {
        reg_webapi::take_media_chunks_vm(&mut self.vm)
    }

    pub(super) fn gate_external_script_url(
        &mut self,
        raw_url: &str,
        resolved: &str,
    ) -> Result<String, JsTrap> {
        let audit_url = if resolved.is_empty() { raw_url } else { resolved };
        self.vm.egress_attempts.push(audit_url.to_string());
        let base_url = self.document_base_url();
        let canon = CanonicalHttpUrl::resolve(&base_url, raw_url)?;
        if !self.vm.policy().net.allowed_hosts.is_empty() {
            check_egress_url(canon.as_str(), &self.vm.policy().net)
        } else {
            Ok(canon.into_string())
        }
    }

    pub fn take_pending_script_chunks(&mut self) -> Vec<PendingScriptChunk> {
        let raw = self.doc.take_pending_script_chunks_raw();
        let mut out = Vec::with_capacity(raw.len());
        let base_url = if raw.is_empty() {
            String::new()
        } else {
            self.document_base_url()
        };
        for (id, raw_src, elem_id) in raw {
            let resolved = match CanonicalHttpUrl::resolve(&base_url, &raw_src) {
                Ok(c) => c.into_string(),
                Err(_) => resolve_script_url(&base_url, &raw_src),
            };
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

    fn execute_script_chunk_source(
        &mut self,
        id: u64,
        elem_id: NodeId,
        label: &str,
        source: &str,
    ) {
        if is_html_script_fallback(source) {
            let trap = JsTrap::EgressBlocked("script_mime_rejected:text/html".to_string());
            self.hydration_faults
                .push(format!("script_chunk_mime_rejected:{id}:{label}:text/html"));
            self.vm.blocked_traps.push(trap);
            self.fire_script_chunk_event(elem_id, "error");
            return;
        }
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
            let mut dummy = crate::agent_types::EventLoopTick::default();
            self.drain_microtasks_or_record(
                &format!("script_chunk_microtask_trap:{id}:{label}"),
                &mut dummy,
            );
        }
        self.fire_script_chunk_event(elem_id, "load");
    }

    pub(super) fn deliver_pending_script_chunks(
        &mut self,
        start: Instant,
        budget_us: u64,
        tick: &mut crate::agent_types::EventLoopTick,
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
                let Some((elem_id, resolved)) = self.pending_script_waiters.remove(&chunk.id)
                else {
                    continue;
                };
                match self.gate_external_script_url(&resolved, &resolved) {
                    Ok(clean) => match (loader.0)(&clean) {
                        Ok(src) => {
                            self.execute_script_chunk_source(chunk.id, elem_id, &clean, &src);
                        }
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
        let base_url = self.document_base_url();
        let resolved = resolve_script_url(&base_url, url);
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
        if is_html_script_fallback(source) {
            let trap = JsTrap::EgressBlocked("script_mime_rejected:text/html".to_string());
            let msg = format!("external_script_blocked:{clean}:{trap:?}");
            self.vm.blocked_traps.push(trap);
            self.record_script_fault(
                script_index,
                &clean,
                "script_mime_rejected:text/html".to_string(),
            );
            return Err(msg);
        }
        let res = self.eval_page_script_checked(script_index, &clean, source);
        self.relayout_if_dirty();
        self.invalidate_state_hash();
        res.map_err(|trap| format!("external_script_trap:{clean}:{trap:?}"))
    }

    pub(super) fn load_external_script_tag(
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
            Ok(js) => {
                if is_html_script_fallback(&js) {
                    self.vm.blocked_traps.push(JsTrap::EgressBlocked(
                        "script_mime_rejected:text/html".to_string(),
                    ));
                    self.record_script_fault(
                        script_index,
                        &clean,
                        "script_mime_rejected:text/html".to_string(),
                    );
                    return false;
                }
                self.eval_page_script_checked(script_index, &clean, &js).is_ok()
            }
            Err(err) => {
                let msg = format!("script_fetch_failed:{err}");
                self.record_script_fault(script_index, &clean, msg);
                false
            }
        }
    }
}
