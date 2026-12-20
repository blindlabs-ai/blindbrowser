//! Page load lifecycle, preseeded module registration, and initial script plan execution.

use super::super::canonical_url::CanonicalHttpUrl;
use super::event_loop::{STAGE_ESM, STAGE_LAYOUT, STAGE_OBSERVERS, STAGE_PAINT, STAGE_STYLE};
use super::url_airlock::{decode_data_js_url, resolve_script_url};
use super::BrowserTab;
use crate::agent_types::{effect_lane, BrowserError, EventLoopTick, PageLoadReport};
use crate::browser::module_loader::{build_html_script_plan, RootModuleEntry};
use crate::html5_tree::parse_html5;
use crate::html_dom::{NodeKind, ScriptTag};
use crate::html_sanitize::{decode_entities, is_zerojs_script_type, parse_attrs};
use crate::reg_vm::RegVm;
use crate::sha256::sha256;
use crate::zero_js_ast::JsTrap;
use crate::zero_js_dom::JsPolicy;

const MAX_STATIC_BODY_ONLOAD_BYTES: usize = 4096;

fn is_tag_delim(b: u8) -> bool {
    b.is_ascii_whitespace() || b == b'>' || b == b'/'
}

fn scan_tag_close_gt(bytes: &[u8], start: usize) -> Option<(usize, bool)> {
    let mut i = start;
    let mut quote: Option<u8> = None;
    while let Some(&b) = bytes.get(i) {
        if let Some(q) = quote {
            if b == q {
                quote = None;
            }
        } else if b == b'"' || b == b'\'' {
            quote = Some(b);
        } else if b == b'>' {
            let mut j = i;
            while j > start && bytes.get(j - 1).is_some_and(u8::is_ascii_whitespace) {
                j -= 1;
            }
            let self_closing = j > start && bytes.get(j - 1) == Some(&b'/');
            return Some((i, self_closing));
        }
        i = i.saturating_add(1);
    }
    None
}

fn skip_comment_body(bytes: &[u8], start: usize) -> Option<usize> {
    let mut i = start;
    while let Some(tail) = bytes.get(i..i.saturating_add(3)) {
        if tail == b"-->" {
            return Some(i.saturating_add(3));
        }
        i = i.saturating_add(1);
    }
    None
}

fn skip_to_gt(bytes: &[u8], mut i: usize) -> Option<usize> {
    while let Some(&b) = bytes.get(i) {
        i = i.saturating_add(1);
        if b == b'>' {
            return Some(i);
        }
    }
    None
}

fn matches_tag_at(bytes: &[u8], start: usize, tag: &[u8]) -> bool {
    bytes
        .get(start..start.saturating_add(tag.len()))
        .is_some_and(|s| s.eq_ignore_ascii_case(tag))
        && bytes
            .get(start.saturating_add(tag.len()))
            .copied()
            .is_some_and(is_tag_delim)
}

fn skip_inert_element(bytes: &[u8], mut i: usize, tag: &[u8], nested: bool) -> Option<usize> {
    let mut depth: usize = 1;
    while i < bytes.len() {
        if bytes.get(i) != Some(&b'<') {
            i = i.saturating_add(1);
            continue;
        }
        if nested && bytes.get(i..i.saturating_add(4)) == Some(b"<!--") {
            i = skip_comment_body(bytes, i.saturating_add(4))?;
            continue;
        }
        if bytes.get(i.saturating_add(1)) == Some(&b'/')
            && matches_tag_at(bytes, i.saturating_add(2), tag)
        {
            i = skip_to_gt(bytes, i.saturating_add(2 + tag.len()))?;
            depth = depth.saturating_sub(1);
            if depth == 0 {
                return Some(i);
            }
            continue;
        }
        if nested && matches_tag_at(bytes, i.saturating_add(1), tag) {
            let (gt, self_closing) = scan_tag_close_gt(bytes, i.saturating_add(1 + tag.len()))?;
            if !self_closing {
                depth = depth.saturating_add(1);
            }
            i = gt.saturating_add(1);
            continue;
        }
        i = i.saturating_add(1);
    }
    None
}

/// Extracts the server-authored `onload` attribute from the first real `<body>` start tag.
fn extract_static_body_onload(html: &str) -> Option<String> {
    let bytes = html.as_bytes();
    let mut i: usize = 0;
    while i < bytes.len() {
        if bytes.get(i) != Some(&b'<') {
            i = i.saturating_add(1);
            continue;
        }
        if bytes.get(i..i.saturating_add(4)) == Some(b"<!--") {
            i = skip_comment_body(bytes, i.saturating_add(4))?;
            continue;
        }
        let next = bytes.get(i.saturating_add(1)).copied()?;
        if next == b'!' || next == b'?' || next == b'/' {
            i = skip_to_gt(bytes, i.saturating_add(2))?;
            continue;
        }
        if !next.is_ascii_alphabetic() {
            i = i.saturating_add(1);
            continue;
        }
        let t_start = i.saturating_add(1);
        let mut t_end = t_start;
        while bytes
            .get(t_end)
            .copied()
            .is_some_and(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        {
            t_end = t_end.saturating_add(1);
        }
        if !bytes.get(t_end).copied().is_some_and(is_tag_delim) {
            return None;
        }
        let (gt, self_closing) = scan_tag_close_gt(bytes, t_end)?;
        let tag_bytes = bytes.get(t_start..t_end)?;
        let after = gt.saturating_add(1);
        if tag_bytes.eq_ignore_ascii_case(b"body") {
            let attrs_slice = html.get(t_end..gt).unwrap_or("");
            let raw = parse_attrs(attrs_slice)
                .into_iter()
                .find(|(k, _)| k == "onload")
                .map(|(_, v)| v)?;
            let decoded = decode_entities(&raw);
            let trimmed = decoded.trim();
            if trimmed.is_empty() || trimmed.len() > MAX_STATIC_BODY_ONLOAD_BYTES {
                return None;
            }
            return Some(trimmed.to_string());
        }
        let lower = tag_bytes.to_ascii_lowercase();
        let inert = match lower.as_slice() {
            b"script" | b"style" | b"textarea" | b"title" | b"noscript" => Some(false),
            b"template" | b"svg" => Some(true),
            _ => None,
        };
        if let Some(nested) = inert {
            i = if nested && self_closing {
                after
            } else {
                skip_inert_element(bytes, after, &lower, nested)?
            };
        } else {
            i = after;
        }
    }
    None
}

fn is_deferred_js_script_type(raw_ty: &str) -> bool {
    let head = raw_ty.split(';').next().unwrap_or("").trim();
    if head.is_empty()
        || head.eq_ignore_ascii_case("module")
        || is_zerojs_script_type(head)
    {
        return false;
    }
    let low = head.to_ascii_lowercase();
    low.ends_with("javascript") || low.ends_with("ecmascript")
}

impl BrowserTab {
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
        let deferred_hashes: Vec<[u8; 32]> = self
            .doc
            .nodes
            .iter()
            .filter_map(|node| {
                let NodeKind::Element(el) = &node.kind else {
                    return None;
                };
                if el.tag != "script" || self.doc.is_in_inert_template(node.id) {
                    return None;
                }
                let has_src = self
                    .doc
                    .get_attr(node.id, "src")
                    .is_some_and(|s| !s.trim().is_empty());
                if has_src {
                    return None;
                }
                if !self
                    .doc
                    .get_attr(node.id, "type")
                    .is_some_and(is_deferred_js_script_type)
                {
                    return None;
                }
                let body = self.doc.text_content(node.id);
                if body.trim().is_empty() {
                    return None;
                }
                Some(sha256(body.as_bytes()))
            })
            .take(256)
            .collect();
        for digest in deferred_hashes {
            let _ = self.doc.record_server_deferred_script_hash(digest);
        }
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
        self.static_body_onload = extract_static_body_onload(html);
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

        let base_url = self.document_base_url();
        let plan = build_html_script_plan(&self.doc, &base_url);
        self.module_graph.import_map = plan.import_map;
        self.sync_import_map_aliases_to_vm();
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
        for preload_url in plan.modulepreload_urls {
            if let Ok(canon_preload) = CanonicalHttpUrl::resolve(&base_url, &preload_url) {
                let _ = self.module_graph.enqueue_preload_url(canon_preload.into_string());
            }
        }
        let _ = self.pump_module_loader();
        self.sync_bare_module_aliases();
        self.sync_module_records();

        let mut scripts_executed: usize = 0;
        let mut data_scripts_seen: usize = 0;
        for step in plan.steps {
            if let Some(nid) = step.node_id {
                self.doc.mark_script_already_started(nid);
            }
            if !step.is_module {
                let ran = match &step.tag {
                    ScriptTag::Inline(src) => self
                        .eval_page_script_with_node(step.script_index, step.node_id, "<inline>", src)
                        .is_ok(),
                    ScriptTag::External(src_url) => self.load_external_script_tag(
                        step.script_index,
                        step.node_id,
                        &base_url,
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
                        let _ = self.module_graph.register_source(key.clone(), &base_url, src);
                        self.module_graph.root_entries.push(RootModuleEntry {
                            script_index: step.script_index,
                            specifier_key: key,
                            base_url: base_url.clone(),
                            is_inline: true,
                        });
                    }
                    ScriptTag::External(src_url) => {
                        let resolved = resolve_script_url(&base_url, &src_url);
                        if resolved.get(..5).is_some_and(|p| p.eq_ignore_ascii_case("data:")) {
                            match decode_data_js_url(&resolved) {
                                Ok(Some(js)) => {
                                    let under_cap = self
                                        .max_data_scripts
                                        .is_none_or(|cap| data_scripts_seen < cap);
                                    if under_cap {
                                        data_scripts_seen = data_scripts_seen.saturating_add(1);
                                        let _ = self.module_graph.register_source(
                                            resolved.clone(),
                                            &base_url,
                                            js,
                                        );
                                        self.module_graph.root_entries.push(RootModuleEntry {
                                            script_index: step.script_index,
                                            specifier_key: resolved,
                                            base_url: base_url.clone(),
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

        let (mut new_dyn, mod_roots_ok) = self.drain_and_settle_esm("load", None, 1);
        scripts_executed = scripts_executed.saturating_add(mod_roots_ok);
        if self.dispatch_dynamic_stylesheet_loads() > 0 {
            let (css_dyn, css_mod_ok) = self.drain_and_settle_esm("load_css", None, 16);
            new_dyn |= css_dyn;
            scripts_executed = scripts_executed.saturating_add(css_mod_ok);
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

    /// Executes server-origin `<body onload=...>` once inside the W^X RegVm airlock.
    pub(super) fn fire_static_body_onload_if_needed(&mut self, tick: &mut EventLoopTick) {
        let Some(code) = self.static_body_onload.take() else {
            return;
        };
        let onload_sym = self.vm.syms.intern("onload");
        if self.vm.globals.contains_key(&onload_sym) {
            return;
        }
        let max_bytes = self.vm.policy().max_script_bytes;
        if code.len() > max_bytes {
            let trap = JsTrap::RuntimeError(format!(
                "script_bytes_exceeded:{}>{max_bytes}",
                code.len()
            ));
            self.hydration_faults
                .push(format!("lifecycle_body_onload_trap:{trap:?}"));
            self.vm.blocked_traps.push(trap);
            return;
        }
        tick.tasks_ran = tick.tasks_ran.saturating_add(1);
        self.vm.fuel_limit = self.vm.fuel_used.saturating_add(self.vm.policy.max_fuel);
        if let Err(trap) = self.vm.eval_ts_with_doc(&code, Some(&mut self.doc)) {
            if self.vm.blocked_traps.last() != Some(&trap) {
                self.vm.blocked_traps.push(trap.clone());
            }
            self.hydration_faults
                .push(format!("lifecycle_body_onload_trap:{trap:?}"));
        }
        self.drain_microtasks_or_record("lifecycle_body_onload_microtask_trap", tick);
    }
}
