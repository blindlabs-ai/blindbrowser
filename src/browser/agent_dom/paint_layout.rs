//! Stylesheet caching, incremental paint-only patching, relayout, and image/CSS link scans.

use super::url_airlock::resolve_script_url;
use super::BrowserTab;
use crate::agent_types::{effect_lane, EventLoopTick};
use crate::css_cascade::{CssRuleV2, MediaEnv, RuleIndex, StyleV2};
use crate::css_grid_table::css_stack::collect_doc_style_nodes;
use crate::css_grid_table::layout_document_v2_with_rules;
use crate::css_layout::{ColorRgba, PaintCmd};
use crate::css_measure::parse_doc_rules_and_index;
use crate::css_props::parse_color;
use crate::css_text::text_width_px_styled;
use crate::html_dom::{find_inline_decl_span, Document, ElementData, NodeId, NodeKind};
use crate::nanbox::JsWord;
use crate::reg_intrinsics::reg_webapi;

#[derive(Clone, Debug)]
pub(super) struct CachedStylesheet {
    pub(super) key_hash: u64,
    pub(super) viewport_w: u32,
    pub(super) viewport_h: u32,
    pub(super) dark_mode: bool,
    pub(super) style_gen: u64,
    pub(super) adopted_style_gen: u64,
    pub(super) rules: Vec<CssRuleV2>,
    pub(super) index: RuleIndex,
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

fn patch_text_run(
    paint_cmds: &mut [PaintCmd],
    cmd_idx: usize,
    new_text: &str,
    st: &StyleV2,
    dirty_rect: &mut Option<[i32; 4]>,
) -> bool {
    let Some(PaintCmd::TextRun { x, y, text, font_size, bold, .. }) =
        paint_cmds.get_mut(cmd_idx)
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

fn parse_inline_simple_color(inline_style: &str, prop: &str) -> Result<Option<ColorRgba>, ()> {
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

impl BrowserTab {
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

    pub(super) fn relayout(&mut self) {
        let mut env = MediaEnv::new(self.viewport_w, self.viewport_h);
        env.dark_mode = self.prefers_dark;
        self.ensure_cached_css(&env);
        let Some(cached) = self.cached_css.as_ref() else {
            return;
        };
        let (scene, styles, node_to_paint_cmd) =
            layout_document_v2_with_rules(&self.doc, &cached.rules, Some(&cached.index), &env);
        self.layout = scene;
        crate::webapi::webapi_observers::sync_vm_layout_bounds(&mut self.vm, &self.layout);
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
                let rect_h = st_line_height.max(*font_size).max(1) as i32;
                union_dirty_rect(last_dirty_rect, [*x as i32, *y as i32, w.max(1) as i32, rect_h]);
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
                            patch_text_run(
                                paint_cmds,
                                first_text,
                                new_text,
                                st_child,
                                last_dirty_rect,
                            )
                        })
                };
                if !ok_text {
                    return false;
                }
            }
        }
        let prev_mask = inline_color_mask[nid];
        Self::patch_element_inline_color(
            doc,
            paint_cmds,
            layout_styles,
            last_dirty_rect,
            nid,
            el,
            children,
            cmds,
            prev_mask,
            text_count,
        ) && Self::patch_element_inline_bg(
            paint_cmds,
            layout_styles,
            last_dirty_rect,
            nid,
            el,
            prev_mask,
            fill_count,
            first_fill,
        )
    }

    pub(super) fn patch_paint_only(&mut self) -> bool {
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

    pub(super) fn relayout_if_dirty(&mut self) {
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

    pub fn layout_dirty_gen(&self) -> u64 {
        self.last_layout_dirty_gen
    }

    pub(super) fn refresh_media_queries_and_layout(&mut self) {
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
        self.effect_epoch[effect_lane::CSS] =
            self.effect_epoch[effect_lane::CSS].saturating_add(1);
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

    fn push_srcset_urls(base_url: &str, srcset: &str, out: &mut Vec<(String, String)>) {
        for cand in srcset.split(',') {
            let trimmed = cand.split_ascii_whitespace().next().map(str::trim);
            if let Some(raw) = trimmed.filter(|s| !s.is_empty()) {
                out.push((raw.to_string(), resolve_script_url(base_url, raw)));
            }
        }
    }

    fn collect_doc_image_urls(&self) -> Vec<(String, String)> {
        let mut out = Vec::new();
        let base_url = self.document_base_url();
        for node in &self.doc.nodes {
            let NodeKind::Element(el) = &node.kind else { continue };
            if self.doc.is_in_inert_template(node.id) {
                continue;
            }
            let is_picture_source = el.tag == "source"
                && node
                    .parent
                    .is_some_and(|pid| self.doc.element(pid).is_some_and(|pe| pe.tag == "picture"));
            if el.tag == "img" || is_picture_source {
                let src_opt = self.doc.get_attr(node.id, "src").map(str::trim);
                if let Some(src) = src_opt.filter(|s| !s.is_empty()) {
                    out.push((src.to_string(), resolve_script_url(&base_url, src)));
                }
                if let Some(srcset) = self.doc.get_attr(node.id, "srcset") {
                    Self::push_srcset_urls(&base_url, srcset, &mut out);
                }
            }
        }
        out
    }

    pub(super) fn snapshot_initial_images(&mut self) {
        self.seen_image_urls.clear();
        for (_, resolved) in self.collect_doc_image_urls() {
            self.seen_image_urls.insert(resolved);
        }
        self.last_img_scan_dirty_gen = self.doc.dirty_gen;
    }

    pub(super) fn scan_dynamic_image_fetches(&mut self) -> usize {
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
                    self.seen_image_urls.insert(clean.clone());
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

    pub(super) fn is_stylesheet_link(&self, nid: NodeId) -> bool {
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

    pub(super) fn snapshot_initial_stylesheets(&mut self) {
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

    pub(super) fn dispatch_dynamic_stylesheet_loads(&mut self) -> usize {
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
        let base_url = if new_links.is_empty() {
            String::new()
        } else {
            self.document_base_url()
        };
        for (nid, href) in new_links {
            self.seen_stylesheet_links.insert(nid);
            let resolved = resolve_script_url(&base_url, &href);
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
}
