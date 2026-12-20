//! ES module graph records, import maps, DFS evaluation, dynamic imports, and pumping.

use super::super::canonical_url::CanonicalHttpUrl;
use super::url_airlock::{decode_data_js_url, is_html_script_fallback, resolve_script_url};
use super::BrowserTab;
use crate::agent_types::{effect_lane, EventLoopTick};
use crate::browser::module_loader::{is_url_like_specifier, ImportMap, RootModuleEntry};
use crate::constants::vm_sentinels::MAX_DYNAMIC_SCRIPT_CHUNKS;
use crate::html_dom::{NodeId, NodeKind};
use crate::nanbox::JsWord;
use crate::zero_js_ast::JsTrap;
use std::collections::HashSet;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum ModuleRecordState {
    Unlinked,
    Fetching,
    Linked,
    Evaluated,
    Failed,
}

impl ModuleRecordState {
    pub(super) fn as_str(self) -> &'static str {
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
pub(super) struct ModuleRecord {
    pub(super) base_url: String,
    pub(super) state: ModuleRecordState,
    pub(super) deps: Vec<String>,
    pub(super) pending_promises: Vec<u32>,
}

impl BrowserTab {
    pub fn module_record_state(&self, url: &str) -> Option<&'static str> {
        let doc_base = self.document_base_url();
        let resolved = self.module_graph.resolve_specifier(url, &doc_base);
        self.module_records
            .get(&resolved)
            .or_else(|| self.module_records.get(url))
            .map(|rec| rec.state.as_str())
    }

    fn vm_resolve_specifier_mirror(base: &str, raw: &str) -> String {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return String::new();
        }
        if is_url_like_specifier(trimmed) || trimmed.starts_with("//") {
            if let Ok(canon) = CanonicalHttpUrl::resolve(base, trimmed) {
                return canon.into_string();
            }
            return resolve_script_url(base, trimmed);
        }
        trimmed.to_string()
    }

    pub(super) fn sync_dynamic_import_maps(&mut self) {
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
        if !to_merge.is_empty() {
            let doc_base = self.document_base_url();
            for (nid, json) in to_merge {
                self.seen_importmap_nodes.insert(nid);
                self.module_graph
                    .import_map
                    .merge(ImportMap::parse(&json, &doc_base));
                self.module_graph.bump_revision();
            }
            self.sync_import_map_aliases_to_vm();
        }
    }

    pub(super) fn sync_import_map_aliases_to_vm(&mut self) {
        let pairs: Vec<(String, String)> = self
            .module_graph
            .import_map
            .import_aliases()
            .map(|(bare, canonical)| (bare.to_string(), canonical.to_string()))
            .collect();
        for (bare, canonical) in pairs {
            self.vm.register_module_alias(bare, canonical);
        }
    }

    pub(super) fn record_bare_alias(&mut self, bare: &str, target: &str) {
        if bare.is_empty() || target.is_empty() || bare == target {
            return;
        }
        if !self.bare_module_aliases.iter().any(|(b, t)| b == bare && t == target) {
            self.bare_module_aliases.push((bare.to_string(), target.to_string()));
        }
    }

    pub(super) fn sync_bare_module_aliases(&mut self) {
        let pairs = self.bare_module_aliases.clone();
        for (bare, target) in pairs {
            if self.module_graph.evaluated_modules.contains(&target) {
                if let Some(&ns) = self.vm.module_namespaces.get(&target) {
                    self.vm.module_namespaces.entry(bare).or_insert(ns);
                }
            }
        }
    }

    pub(super) fn sync_unscoped_bare_aliases_for_key(&mut self, key: &str, base_url: &str) {
        let doc_base = self.document_base_url();
        let specs: Vec<String> = self
            .module_graph
            .cached_specifiers(key)
            .map(str::to_string)
            .collect();
        for raw_spec in specs {
            let trimmed = raw_spec.trim();
            if trimmed.is_empty() || is_url_like_specifier(trimmed) {
                continue;
            }
            let page_res = self.module_graph.resolve_specifier(trimmed, &doc_base);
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

    pub(super) fn sync_module_records(&mut self) {
        let rev = self.module_graph.revision();
        let ns_len = self.vm.module_namespaces.len();
        if rev == self.module_graph.synced_revision && ns_len == self.module_graph.synced_ns_len {
            return;
        }
        let vm_ns_keys: Vec<String> = self
            .vm
            .module_namespaces
            .keys()
            .filter(|k| {
                !self.module_graph.failed_modules.contains(*k)
                    && !self.module_graph.sources.contains_key(*k)
                    && !self.bare_module_aliases.iter().any(|(b, _)| b == *k)
                    && !self.module_graph.evaluated_modules.contains(*k)
            })
            .cloned()
            .collect();
        for key in vm_ns_keys {
            self.module_graph.mark_evaluated(key);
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
        let source_keys: Vec<String> = self.module_graph.sources.keys().cloned().collect();
        for key in source_keys {
            let base = self
                .module_records
                .get(&key)
                .map(|r| r.base_url.clone())
                .unwrap_or_else(|| key.clone());
            let deps: Vec<String> = self
                .module_graph
                .cached_specifiers(&key)
                .map(|s| self.module_graph.resolve_specifier(s, &base))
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
        self.module_graph.synced_revision = self.module_graph.revision;
        self.module_graph.synced_ns_len = self.vm.module_namespaces.len();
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
                    self.vm.unpin_prom(pid);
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
                    self.vm.unpin_prom(pid);
                }
            }
        }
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

    pub(super) fn drain_vm_requested_modules(&mut self) -> bool {
        self.sync_dynamic_import_maps();
        let mut added = false;
        let doc_base = self.document_base_url();
        for req_url in self.vm.drain_requested_modules() {
            let resolved = self.module_graph.resolve_specifier(&req_url, &doc_base);
            if resolved != req_url {
                self.record_bare_alias(&req_url, &resolved);
            }
            if self.module_graph.evaluated_modules.contains(&resolved) {
                if let Some(&ns) = self.vm.module_namespaces.get(&resolved) {
                    if req_url != resolved {
                        self.vm.module_namespaces.insert(req_url, ns);
                    }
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
            let resolved = self.module_graph.resolve_specifier(&req_url, &doc_base);
            if resolved != req_url {
                self.record_bare_alias(&req_url, &resolved);
            }
            let state = if self.module_graph.failed_modules.contains(&resolved) {
                ModuleRecordState::Failed
            } else if self.module_graph.evaluated_modules.contains(&resolved) {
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
                    self.vm.pin_prom(pid);
                    self.module_graph.bump_revision();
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
            if !self.module_graph.sources.contains_key(&key) {
                ready = false;
                continue;
            }
            for raw_spec in self.module_graph.cached_specifiers(&key) {
                let dep_key = self.module_graph.resolve_specifier(raw_spec, &base);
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
                } else if is_url_like_specifier(&dep_key)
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

        let raw_specs: Vec<String> = self
            .module_graph
            .cached_specifiers(key)
            .map(str::to_string)
            .collect();
        let mut deps: Vec<(String, String)> = Vec::with_capacity(raw_specs.len());
        let mut executed_count = 0usize;
        for raw_spec in raw_specs {
            let dep_key = self.module_graph.resolve_specifier(&raw_spec, base_url);
            if dep_key != key {
                if self.module_graph.failed_modules.contains(&dep_key) {
                    visiting.remove(key);
                    self.module_graph.mark_failed(key.to_string());
                    return Err(JsTrap::RuntimeError(format!("module_failed:{dep_key}")));
                }
                if self.module_graph.sources.contains_key(&dep_key)
                    || self.module_graph.evaluated_modules.contains(&dep_key)
                {
                    match self.eval_module_dfs(&dep_key, &dep_key, script_index, false, visiting) {
                        Ok(cnt) => executed_count = executed_count.saturating_add(cnt),
                        Err(trap) => {
                            visiting.remove(key);
                            self.module_graph.mark_failed(key.to_string());
                            return Err(trap);
                        }
                    }
                }
            }
            deps.push((raw_spec, dep_key));
        }

        let mut saved_aliases: Vec<(String, Option<JsWord>)> = Vec::new();
        let mut persistent_bare: Vec<(String, String)> = Vec::new();
        let doc_base = self.document_base_url();
        for (raw_spec, dep_key) in &deps {
            let trimmed = raw_spec.trim();
            let vm_key = Self::vm_resolve_specifier_mirror(key, raw_spec);
            if vm_key != *dep_key {
                if let Some(&dep_ns) = self.vm.module_namespaces.get(dep_key) {
                    let is_unscoped = !is_url_like_specifier(trimmed)
                        && self.module_graph.resolve_specifier(trimmed, &doc_base) == *dep_key;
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
            self.vm.register_module_source(key.to_string(), source.clone());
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
                self.module_graph.mark_evaluated(key.to_string());
                self.sync_bare_module_aliases();
                Ok(executed_count.saturating_add(1))
            }
            Err(trap) => {
                if self.vm.blocked_traps.last() != Some(&trap) {
                    self.vm.blocked_traps.push(trap.clone());
                }
                let fault_label = if is_inline { "<inline-module>" } else { key };
                self.record_script_fault(script_index, fault_label, format!("{trap:?}"));
                self.module_graph.mark_failed(key.to_string());
                Err(trap)
            }
        }
    }

    pub(super) fn evaluate_ready_module_roots(&mut self) -> (usize, usize) {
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
                self.module_graph.mark_failed(root.specifier_key);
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

    fn record_module_failure(&mut self, urls: &[&str], err_label: &str) {
        for u in urls {
            self.module_graph.remove_pending_and_speculative(u);
            self.module_graph.mark_failed((*u).to_string());
        }
        let primary = urls.first().copied().unwrap_or("");
        self.record_script_fault(self.doc.script_tags.len(), primary, err_label.to_string());
    }

    fn drop_speculative_preload(&mut self, urls: &[&str]) {
        for u in urls {
            self.module_graph.drop_speculative(u);
        }
    }

    fn admit_module_source(
        &mut self,
        mod_url: &str,
        clean: &str,
        base_url: &str,
        src: &str,
        is_speculative: bool,
    ) -> bool {
        if is_html_script_fallback(src) {
            if is_speculative {
                self.drop_speculative_preload(&[clean, mod_url]);
            } else {
                self.vm.blocked_traps.push(JsTrap::EgressBlocked(
                    "script_mime_rejected:text/html".to_string(),
                ));
                self.record_module_failure(&[clean, mod_url], "script_mime_rejected:text/html");
            }
            return false;
        }
        if src.len() > self.vm.policy().max_script_bytes {
            if is_speculative {
                self.drop_speculative_preload(&[clean, mod_url]);
            } else {
                let trap = JsTrap::RuntimeError(format!(
                    "script_bytes_exceeded:{}>{}",
                    src.len(),
                    self.vm.policy().max_script_bytes
                ));
                self.vm.blocked_traps.push(trap.clone());
                let msg = format!("{trap:?}");
                self.record_module_failure(&[clean, mod_url], &msg);
            }
            return false;
        }
        let _ = self.module_graph.register_source(clean.to_string(), base_url, src.to_string());
        if mod_url != clean {
            let _ = self.module_graph.register_source(
                mod_url.to_string(),
                base_url,
                src.to_string(),
            );
        }
        self.sync_unscoped_bare_aliases_for_key(clean, base_url);
        true
    }

    fn promote_preseeded_module(
        &mut self,
        mod_url: &str,
        doc_base: &str,
        is_speculative: bool,
    ) -> Option<bool> {
        if self.preseeded_modules.is_empty() {
            return None;
        }
        let raw_key = if self.preseeded_modules.contains_key(mod_url) {
            mod_url.to_string()
        } else {
            self.preseeded_modules.keys().find(|k| {
                let t = k.trim();
                let r = if !is_url_like_specifier(t) {
                    self.module_graph.resolve_specifier(t, doc_base)
                } else if let Ok(c) = CanonicalHttpUrl::resolve(doc_base, t) {
                    c.into_string()
                } else {
                    return false;
                };
                r == mod_url
            })?.clone()
        };
        let src = self.preseeded_modules.get(&raw_key)?.clone();
        if crate::zero_js_dom::url_has_path_smuggling(mod_url)
            || (is_url_like_specifier(mod_url)
                && crate::reg_intrinsics_std::check_url_hygiene(mod_url).is_err())
        {
            return None;
        }
        if !self.vm.policy().net.allowed_hosts.is_empty()
            && crate::zero_js_dom::check_egress_url(mod_url, &self.vm.policy().net).is_err()
        {
            return None;
        }
        let ok = self.admit_module_source(mod_url, mod_url, mod_url, &src, is_speculative);
        if ok {
            if !self.async_fetch_enabled && self.script_loader.is_none() {
                self.vm.register_module_source(mod_url.to_string(), src);
            }
            let rt = raw_key.trim();
            if rt != mod_url && !rt.starts_with('.') {
                self.record_bare_alias(rt, mod_url);
                self.vm.register_module_alias(rt.to_string(), mod_url.to_string());
            }
        }
        Some(ok)
    }

    pub(super) fn pump_module_loader(&mut self) -> bool {
        let loader = self.script_loader.as_ref().or(self.fetch_hook.as_ref()).cloned();
        let doc_base = self.document_base_url();
        let mut fetched_any = false;
        for _ in 0..MAX_DYNAMIC_SCRIPT_CHUNKS {
            let pending = self.module_graph.pending_urls();
            if pending.is_empty() {
                break;
            }
            let mut progressed = false;
            for mod_url in pending {
                let is_speculative = self.module_graph.speculative_preloads.contains(&mod_url);
                match decode_data_js_url(&mod_url) {
                    Ok(Some(src)) => {
                        if self.admit_module_source(
                            &mod_url,
                            &mod_url,
                            &doc_base,
                            &src,
                            is_speculative,
                        ) {
                            fetched_any = true;
                            progressed = true;
                        }
                        continue;
                    }
                    Err(trap) => {
                        self.vm.blocked_traps.push(trap.clone());
                        if is_speculative {
                            self.drop_speculative_preload(&[&mod_url]);
                        } else {
                            self.record_module_failure(&[&mod_url], &format!("{trap:?}"));
                        }
                        continue;
                    }
                    Ok(None) => {}
                }
                if let Some(ok) = self.promote_preseeded_module(&mod_url, &doc_base, is_speculative)
                {
                    if ok {
                        fetched_any = true;
                        progressed = true;
                    }
                    continue;
                }
                let Some(ref loader) = loader else {
                    continue;
                };
                match self.gate_external_script_url(&mod_url, &mod_url) {
                    Ok(clean) => match (loader.0)(&clean) {
                        Ok(src) => {
                            if self.admit_module_source(
                                &mod_url,
                                &clean,
                                &clean,
                                &src,
                                is_speculative,
                            ) {
                                self.effect_epoch[effect_lane::NET] =
                                    self.effect_epoch[effect_lane::NET].saturating_add(1);
                                fetched_any = true;
                                progressed = true;
                            }
                        }
                        Err(err) => {
                            if is_speculative {
                                self.drop_speculative_preload(&[&clean, &mod_url]);
                            } else {
                                let msg = format!("module_fetch_failed:{err}");
                                self.record_module_failure(&[&clean, &mod_url], &msg);
                            }
                        }
                    },
                    Err(trap) => {
                        self.vm.blocked_traps.push(trap.clone());
                        if is_speculative {
                            self.drop_speculative_preload(&[&mod_url]);
                        } else {
                            self.record_module_failure(&[&mod_url], &format!("{trap:?}"));
                        }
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
        if trimmed.is_empty() || is_html_script_fallback(source) {
            return;
        }
        let doc_base = self.document_base_url();
        let mapped = self.module_graph.resolve_specifier(trimmed, &doc_base);
        let key = if self.url == "about:blank" {
            trimmed.to_string()
        } else if !is_url_like_specifier(trimmed) {
            if mapped != trimmed { mapped } else { trimmed.to_string() }
        } else {
            let Ok(canon) = CanonicalHttpUrl::resolve(&doc_base, trimmed) else {
                return;
            };
            canon.into_string()
        };
        if key.is_empty() {
            return;
        }
        self.preseeded_modules.insert(key, source.to_string());
    }

    pub fn pending_module_urls(&self) -> Vec<String> {
        let mut out = self.module_graph.pending_urls();
        let mut seen: HashSet<String> = out.iter().cloned().collect();
        let doc_base = if self.vm.requested_modules.is_empty() {
            String::new()
        } else {
            self.document_base_url()
        };
        for req in &self.vm.requested_modules {
            let resolved = self.module_graph.resolve_specifier(req, &doc_base);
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
        let doc_base = self.document_base_url();
        let key = match CanonicalHttpUrl::resolve(&doc_base, url) {
            Ok(c) => c.into_string(),
            Err(_) => resolve_script_url(&doc_base, url),
        };
        if key.is_empty()
            || self.module_graph.delivered_modules.contains(&key)
            || self.module_graph.failed_modules.contains(&key)
        {
            return;
        }
        let (clean, owned_src) = match decode_data_js_url(&key) {
            Ok(Some(js_src)) => (key.clone(), Some(js_src)),
            Err(trap) => {
                self.vm.blocked_traps.push(trap.clone());
                self.record_module_failure(&[&key], &format!("{trap:?}"));
                return;
            }
            Ok(None) => match self.gate_external_script_url(url, &key) {
                Ok(c) => (c, None),
                Err(trap) => {
                    self.vm.blocked_traps.push(trap.clone());
                    self.record_module_failure(&[&key], &format!("{trap:?}"));
                    return;
                }
            },
        };
        let eff_base = if owned_src.is_some() { doc_base.as_str() } else { clean.as_str() };
        let eff_source = owned_src.as_deref().unwrap_or(source);
        if is_html_script_fallback(eff_source) {
            self.vm.blocked_traps.push(JsTrap::EgressBlocked(
                "script_mime_rejected:text/html".to_string(),
            ));
            self.record_module_failure(&[&clean], "script_mime_rejected:text/html");
            self.sync_module_records();
            self.finish_dom_mutation();
            return;
        }
        if eff_source.len() > self.vm.policy().max_script_bytes {
            let trap = JsTrap::RuntimeError(format!(
                "script_bytes_exceeded:{}>{}",
                eff_source.len(),
                self.vm.policy().max_script_bytes
            ));
            self.vm.blocked_traps.push(trap.clone());
            self.record_module_failure(&[&clean], &format!("{trap:?}"));
            return;
        }
        self.sync_dynamic_import_maps();
        if !self.async_fetch_enabled && self.script_loader.is_none() {
            self.vm.register_module_source(clean.clone(), eff_source.to_string());
        }
        let raw_trimmed = url.trim();
        if raw_trimmed != clean && !raw_trimmed.starts_with('.') {
            self.vm.register_module_alias(raw_trimmed.to_string(), clean.clone());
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
            if !self.async_fetch_enabled && self.script_loader.is_none() {
                self.vm.register_module_source(p.clone(), eff_source.to_string());
            }
            let _ = self.module_graph.register_source(p, eff_base, eff_source.to_string());
        }
        let _ = self.module_graph.register_source(
            clean.clone(),
            eff_base,
            eff_source.to_string(),
        );
        self.sync_unscoped_bare_aliases_for_key(&clean, eff_base);
        self.effect_epoch[effect_lane::NET] =
            self.effect_epoch[effect_lane::NET].saturating_add(1);
        let (esm_dirty, _) = self.drain_and_settle_esm("module", None, 16);
        if esm_dirty {
            self.effect_epoch[effect_lane::ESM] =
                self.effect_epoch[effect_lane::ESM].saturating_add(1);
        }
        self.finish_dom_mutation();
    }

    pub(super) fn drain_and_settle_esm(
        &mut self,
        trap_prefix: &str,
        mut tick_opt: Option<&mut EventLoopTick>,
        max_rounds: usize,
    ) -> (bool, usize) {
        let initial_load_epoch = max_rounds <= 1;
        let mut esm_dirty = false;
        let mut total_ran = 0usize;
        for _ in 0..max_rounds {
            let mut round_progressed = false;
            if !initial_load_epoch && self.drain_vm_requested_modules() {
                esm_dirty = true;
                round_progressed = true;
            }
            if self.pump_module_loader() {
                self.effect_epoch[effect_lane::NET] =
                    self.effect_epoch[effect_lane::NET].saturating_add(1);
                if !initial_load_epoch {
                    esm_dirty = true;
                }
                round_progressed = true;
            }
            let (_, ran_any) = self.evaluate_ready_module_roots();
            if ran_any > 0 {
                total_ran = total_ran.saturating_add(ran_any);
                if !initial_load_epoch {
                    esm_dirty = true;
                }
                round_progressed = true;
            }
            self.sync_bare_module_aliases();
            self.sync_module_records();
            if !self.vm.microtasks.is_empty() || self.doc.mutation_observers.has_pending_records() {
                let mut dummy = EventLoopTick::default();
                let tick_ref = tick_opt.as_deref_mut().unwrap_or(&mut dummy);
                self.drain_microtasks_or_record(&format!("{trap_prefix}_microtask_trap"), tick_ref);
                round_progressed = true;
                if !initial_load_epoch {
                    esm_dirty = true;
                }
            }
            if !initial_load_epoch && self.dispatch_dynamic_stylesheet_loads() > 0 {
                esm_dirty = true;
                round_progressed = true;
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
}
