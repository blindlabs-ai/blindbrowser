//! Element/Node property projection bridge and layout rectangle calculation.

use crate::html_dom::Document;
use crate::nanbox::{JsWord, SymId};
use crate::reg_intrinsics_std::resolve_page_url;
use crate::reg_vm::RegVm;
use crate::zero_js_ast::JsTrap;

use super::host_prop::{extract_location_host_port, parse_location_parts};

impl RegVm {
    pub(super) fn get_elem_prop_non_obj(
        &mut self,
        _obj: JsWord,
        eid: u32,
        sym: SymId,
        name: &str,
        doc: Option<&Document>,
    ) -> Result<Option<JsWord>, JsTrap> {
        if let Some(val) = self.get_elem_expando(eid, sym) {
            return Ok(Some(val));
        }
        let id = eid as usize;
        self.with_doc_ref(doc, |vm, d| {
            crate::webapi::dom_idl_proj::proj_live_node_prop(vm, d, id, name)
        })
    }

    pub(crate) fn resolve_elem_src_word(&mut self, d: &Document, id: usize) -> JsWord {
        let raw = d.get_attr(id, "src").unwrap_or("").trim();
        let out = if raw.is_empty() {
            String::new()
        } else if raw.starts_with("blob:") {
            raw.to_string()
        } else {
            resolve_page_url(&self.page_url, raw)
        };
        self.alloc_str(out)
    }

    pub(crate) fn anchor_url_part_word(&mut self, raw: &str, prop: &str) -> JsWord {
        let s = anchor_url_part(&self.page_url, raw, prop);
        self.alloc_str(s)
    }

    pub(crate) fn elem_layout_rect(&self, d: &Document, id: usize) -> (u32, u32, u32, u32) {
        let mut cur = Some(id);
        let mut connected = false;
        for _ in 0..512 {
            let Some(nid) = cur else { break };
            if d.has_attr(nid, "hidden") {
                return (0, 0, 0, 0);
            }
            if let Some(st) = d.get_attr(nid, "style") {
                let low = st.to_ascii_lowercase();
                if low.contains("display:none") || low.contains("display: none") {
                    return (0, 0, 0, 0);
                }
            }
            if nid == d.root {
                connected = true;
                break;
            }
            cur = d.node(nid).and_then(|n| n.parent);
        }
        if let Some(&(x, y, w, h)) = self.layout_bounds.get(&(id as u32)) {
            return (x, y, w, h);
        }
        if !connected {
            return (0, 0, 0, 0);
        }
        if let Some((sx, sy, sw, sh)) =
            crate::webapi::webapi_svg_geom::measure_svg_subtree_rect(d, id)
        {
            let (ox, oy) = self.ancestor_svg_offset(d, id);
            return (
                ox.saturating_add(f64_to_u32_pos(sx, false)),
                oy.saturating_add(f64_to_u32_pos(sy, false)),
                f64_to_u32_pos(sw, true),
                f64_to_u32_pos(sh, true),
            );
        }
        let is_root = d
            .element(id)
            .is_some_and(|e| matches!(e.tag.as_str(), "html" | "body"));
        (0, 0, self.viewport_w, if is_root { self.viewport_h } else { 0 })
    }

    fn ancestor_svg_offset(&self, d: &Document, id: usize) -> (u32, u32) {
        let mut cur = d.node(id).and_then(|n| n.parent);
        for _ in 0..512 {
            let Some(nid) = cur else { break };
            if d.element(nid)
                .is_some_and(|e| e.tag.eq_ignore_ascii_case("svg"))
            {
                if let Some(&(x, y, _, _)) = self.layout_bounds.get(&(nid as u32)) {
                    return (x, y);
                }
            }
            cur = d.node(nid).and_then(|n| n.parent);
        }
        (0, 0)
    }
}

fn f64_to_u32_pos(v: f64, ceil_size: bool) -> u32 {
    if !v.is_finite() || v <= 0.0 {
        return 0;
    }
    let rounded = if ceil_size {
        (v - 1e-6).max(0.0).ceil()
    } else {
        v.round()
    };
    rounded.min(f64::from(u32::MAX)) as u32
}

fn anchor_url_part(page_url: &str, raw: &str, prop: &str) -> String {
    if let Ok(p) = crate::reg_intrinsics::reg_webapi::parse_url_components(raw, Some(page_url)) {
        return match prop {
            "pathname" => p.pathname,
            "protocol" => p.protocol,
            "host" => p.host,
            "hostname" => p.hostname,
            "port" => p.port,
            "origin" => p.origin,
            "search" => p.search,
            _ => p.hash,
        };
    }
    let resolved = resolve_page_url(page_url, raw);
    let trimmed = resolved.trim();
    let (protocol, hostname, origin, pathname, search) = parse_location_parts(trimmed);
    let (host, port) = extract_location_host_port(trimmed, &hostname);
    let hash = trimmed
        .find('#')
        .map_or_else(String::new, |h| trimmed.get(h..).unwrap_or("").to_string());
    match prop {
        "pathname" => pathname,
        "protocol" => protocol,
        "host" => host,
        "hostname" => hostname,
        "port" => port,
        "origin" => origin,
        "search" => search,
        _ => hash,
    }
}
