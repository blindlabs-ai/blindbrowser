//! Page load lifecycle, preseeded module registration, and initial script plan execution.

use super::super::canonical_url::CanonicalHttpUrl;
use super::event_loop::{STAGE_ESM, STAGE_LAYOUT, STAGE_OBSERVERS, STAGE_PAINT, STAGE_STYLE};
use super::url_airlock::{decode_data_js_url, is_html_script_fallback, resolve_script_url};
use super::BrowserTab;
use crate::agent_types::{effect_lane, BrowserError, EventLoopTick, PageLoadReport};
use crate::browser::module_loader::{
    build_html_script_plan, is_url_like_specifier, RootModuleEntry,
};
use crate::html5_tree::parse_html5;
use crate::html_dom::{NodeKind, ScriptTag};
use crate::reg_vm::RegVm;
use crate::zero_js_dom::{check_egress_url, JsPolicy};

impl BrowserTab {
    fn register_preseeded_modules_for_page(&mut self, base_url: &str) {
        let preseeded: Vec<(String, String)> = self
            .preseeded_modules
            .iter()
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        for (raw_url, src) in preseeded {
            if src.len() > self.vm.policy().max_script_bytes || is_html_script_fallback(&src) {
                continue;
            }
            let trimmed = raw_url.trim();
            let resolved = if !is_url_like_specifier(trimmed) {
                let mapped = self.module_graph.resolve_specifier(trimmed, base_url);
                if mapped != trimmed { mapped } else { trimmed.to_string() }
            } else {
                let Ok(canon) = CanonicalHttpUrl::resolve(base_url, trimmed) else {
                    continue;
                };
                canon.into_string()
            };
            if is_url_like_specifier(&resolved)
                && CanonicalHttpUrl::resolve(base_url, &resolved).is_err()
            {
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

        let base_url = self.document_base_url();
        let plan = build_html_script_plan(&self.doc, &base_url);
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
        self.register_preseeded_modules_for_page(&base_url);
        for preload_url in plan.modulepreload_urls {
            if let Ok(canon_preload) = CanonicalHttpUrl::resolve(&base_url, &preload_url) {
                let _ = self.module_graph.enqueue_url(canon_preload.into_string());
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
                        self.vm.register_module_source(key.clone(), src.clone());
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
                                        self.vm
                                            .register_module_source(resolved.clone(), js.clone());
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
}
