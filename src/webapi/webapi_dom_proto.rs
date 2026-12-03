//! WHATWG DOM prototype WebIDL accessor descriptors (`Node`, `Element`, `HTMLElement`,
//! `CharacterData`, `HTMLTemplateElement`, `Document`, `DocumentFragment`).

use super::reg_webapi::ensure_sys_dispatch_class;
use super::webapi_dispatch::unwrap_webapi_obj_proto;
use super::webapi_dom_nodes::{init_char_data_common, init_web_kind};
use super::webapi_events::{alloc_web_obj, class_id_by_name, get_obj_str_prop};
use super::webapi_headers_usp::{read_kv_entries, write_kv_entries};
use super::webapi_platform::set_own_prop_slot;
use super::webapi_url::{
    compute_anchor_updated_href, get_detached_anchor_url_prop, get_url_prop,
    set_detached_anchor_url_prop, set_url_prop,
};
use super::webidl_table::DOM_IFACE_ACCESSORS;
use crate::constants::vm_sentinels::{SLOT_HIGH_BIT, SLOT_LEN_MASK};
use crate::constants::webapi::{KEY_KIND, KEY_WEB_ATTRS};
use crate::html_dom::{dom_shadow, Document, DomNodeRole};
use crate::nanbox::{HostBuiltin, JsWord};
use crate::reg_bytecode::{CallSite, Inst, RegOp, RegProto, RegProtoCode};
use crate::reg_vm::{RegClosure, RegVm};
use crate::zero_js_ast::JsTrap;
use std::sync::Arc;

pub(crate) const DOM_GET_PREFIX: &str = "\x01dom_get:";
pub(crate) const DOM_SET_PREFIX: &str = "\x01dom_set:";

fn alloc_dom_accessor_fn(
    vm: &mut RegVm,
    prefix: &str,
    prop: &str,
    is_setter: bool,
) -> Result<JsWord, JsTrap> {
    let hook_name = format!("{prefix}{prop}");
    let hook_sym = vm.syms.intern(&hook_name);
    let sys_cid = ensure_sys_dispatch_class(vm);
    let sys_w = JsWord::from_class_id(sys_cid);
    let param_count = u8::from(is_setter);
    let mut code = RegProtoCode::empty(param_count, false, false, None);
    code.reg_count = 8;
    if is_setter {
        code.ops = vec![
            Inst::abc(RegOp::Move, 3, 0, 0),
            Inst::abc(RegOp::Move, 4, 1, 0),
            Inst::abx(RegOp::LoadConst, 2, 0),
            Inst::abc(RegOp::CallMethod, 5, 2, 0),
            Inst::abc(RegOp::Return, 5, 0, 0),
        ];
        code.call_sites = vec![CallSite { sym: hook_sym, argc: 2, optional: false }];
    } else {
        code.ops = vec![
            Inst::abc(RegOp::Move, 2, 0, 0),
            Inst::abx(RegOp::LoadConst, 1, 0),
            Inst::abc(RegOp::CallMethod, 3, 1, 0),
            Inst::abc(RegOp::Return, 3, 0, 0),
        ];
        code.call_sites = vec![CallSite { sym: hook_sym, argc: 1, optional: false }];
    }
    code.consts = vec![sys_w];
    let pid = vm.protos.len() as u32;
    vm.protos.push(RegProto { code: Arc::new(code), prop_sites: Vec::new() });
    let fid = vm.closures.len() as u32;
    vm.closures.push(RegClosure { proto_id: pid, upvals: Vec::new(), props_obj: None });
    Ok(JsWord::from_func_id(fid))
}

fn install_iface_accessors(
    vm: &mut RegVm,
    poid: u32,
    specs: &[(&str, bool)],
) -> Result<(), JsTrap> {
    let Some(&(first_prop, _)) = specs.first() else {
        return Ok(());
    };
    let first_sym = vm.syms.intern(first_prop);
    if vm.get_accessor(poid, first_sym).is_some() {
        return Ok(());
    }
    for &(prop, has_setter) in specs {
        let sym = vm.syms.intern(prop);
        vm.set_sealed_proto_slot(poid, sym, JsWord::UNDEFINED)?;
        let getter = alloc_dom_accessor_fn(vm, DOM_GET_PREFIX, prop, false)?;
        let setter = if has_setter {
            alloc_dom_accessor_fn(vm, DOM_SET_PREFIX, prop, true)?
        } else {
            JsWord::UNDEFINED
        };
        vm.set_accessor(poid, sym, getter, setter);
    }
    Ok(())
}

/// Ensures materialized WebIDL DOM prototypes carry standard accessor descriptors.
pub(crate) fn ensure_dom_proto_accessors(vm: &mut RegVm) -> Result<(), JsTrap> {
    for &(iface, specs) in DOM_IFACE_ACCESSORS {
        let Some(cid) = class_id_by_name(vm, iface) else {
            continue;
        };
        let key = SLOT_HIGH_BIT | (cid & SLOT_LEN_MASK);
        let Some(&poid) = vm.builtin_protos.get(&key) else {
            continue;
        };
        if vm.objects.get(poid as usize).is_some() {
            install_iface_accessors(vm, poid, specs)?;
        }
    }
    Ok(())
}

fn is_detached_dom_kind(kind: &str) -> bool {
    (kind.starts_with("HTML") && kind != "HTMLCollection")
        || matches!(
            kind,
            "Node"
                | "Element"
                | "SVGElement"
                | "MathMLElement"
                | "DocumentFragment"
                | "ShadowRoot"
                | "CharacterData"
                | "Text"
                | "Comment"
                | "CDATASection"
                | "ProcessingInstruction"
                | "Attr"
                | "Document"
                | "DocumentType"
                | "XMLDocument"
        )
}

fn doc_root_children(d: &Document, elems_only: bool) -> Vec<JsWord> {
    d.node(d.root).map_or_else(Vec::new, |n| {
        n.children
            .iter()
            .copied()
            .filter(|&c| !elems_only || d.element(c).is_some())
            .map(|c| JsWord::from_elem_id(c as u32))
            .collect()
    })
}

fn get_host_doc_prop(
    vm: &mut RegVm,
    recv: JsWord,
    prop: &str,
    doc: Option<&Document>,
) -> Result<JsWord, JsTrap> {
    match prop {
        "firstChild" => vm.with_doc_ref(doc, |_vm, d| {
            Ok(doc_root_children(d, false).into_iter().next().unwrap_or(JsWord::NULL))
        }),
        "lastChild" => vm.with_doc_ref(doc, |_vm, d| {
            Ok(doc_root_children(d, false).into_iter().last().unwrap_or(JsWord::NULL))
        }),
        "childNodes" => {
            let kids = vm.with_doc_ref(doc, |_vm, d| Ok(doc_root_children(d, false)))?;
            vm.alloc_arr(kids)
        }
        "children" => {
            let kids = vm.with_doc_ref(doc, |_vm, d| Ok(doc_root_children(d, true)))?;
            vm.alloc_arr(kids)
        }
        "firstElementChild" => vm.with_doc_ref(doc, |_vm, d| {
            Ok(doc_root_children(d, true).into_iter().next().unwrap_or(JsWord::NULL))
        }),
        "lastElementChild" => vm.with_doc_ref(doc, |_vm, d| {
            Ok(doc_root_children(d, true).into_iter().last().unwrap_or(JsWord::NULL))
        }),
        "childElementCount" => {
            let n = vm.with_doc_ref(doc, |_vm, d| Ok(doc_root_children(d, true).len()))?;
            Ok(JsWord::from_int(n as i32))
        }
        "pointerLockElement" => Ok(JsWord::NULL),
        _ => {
            let sym = vm.syms.intern(prop);
            vm.get_prop_non_obj(recv, sym, doc)
        }
    }
}

pub(crate) fn live_elem_sibling(d: &Document, id: usize, prev: bool) -> JsWord {
    let Some(pid) = d.node(id).and_then(|n| n.parent) else {
        return JsWord::NULL;
    };
    let Some(pnode) = d.node(pid) else {
        return JsWord::NULL;
    };
    let Some(pos) = pnode.children.iter().position(|&c| c == id) else {
        return JsWord::NULL;
    };
    let found = if prev {
        pnode.children[..pos].iter().rev().copied().find(|&c| d.element(c).is_some())
    } else {
        pnode.children[pos + 1..].iter().copied().find(|&c| d.element(c).is_some())
    };
    found.map_or(JsWord::NULL, |c| JsWord::from_elem_id(c as u32))
}

pub(crate) fn is_url_utils_prop(prop: &str) -> bool {
    matches!(
        prop,
        "href"
            | "origin"
            | "protocol"
            | "username"
            | "password"
            | "host"
            | "hostname"
            | "port"
            | "pathname"
            | "search"
            | "hash"
    )
}

pub(crate) fn get_elem_extra_prop(
    vm: &mut RegVm,
    recv: JsWord,
    eid: u32,
    prop: &str,
    doc: Option<&Document>,
) -> Result<JsWord, JsTrap> {
    let id = eid as usize;
    let is_shadow = vm.with_doc_ref(doc, |_vm, d| Ok(d.is_shadow_root(id)))?;
    if is_shadow {
        match prop {
            "host" => {
                return vm.with_doc_ref(doc, |_vm, d| {
                    Ok(dom_shadow::shadow_host_of_node(d, id)
                        .map_or(JsWord::NULL, |hid| JsWord::from_elem_id(hid as u32)))
                });
            }
            "mode" => {
                let mode_s = vm.with_doc_ref(doc, |_vm, d| {
                    Ok(d.node(id)
                        .and_then(|n| match n.node_role {
                            DomNodeRole::ShadowRoot { mode, .. } => Some(
                                if matches!(mode, dom_shadow::ShadowMode::Open) {
                                    "open"
                                } else {
                                    "closed"
                                },
                            ),
                            _ => None,
                        })
                        .unwrap_or("open"))
                })?;
                return Ok(vm.alloc_str(mode_s.to_string()));
            }
            "delegatesFocus" => return Ok(JsWord::FALSE),
            "slotAssignment" => return Ok(vm.alloc_str("named".to_string())),
            "activeElement" | "fullscreenElement" | "pointerLockElement" => {
                return Ok(JsWord::NULL);
            }
            "styleSheets" => return vm.alloc_arr(Vec::new()),
            "adoptedStyleSheets" => {
                if let Some(sym) = vm.syms.get("adoptedStyleSheets") {
                    if let Some(v) = vm.get_elem_expando(eid, sym) {
                        return Ok(v);
                    }
                }
                return vm.alloc_arr(Vec::new());
            }
            _ => {}
        }
    }
    match prop {
        "previousElementSibling" => {
            vm.with_doc_ref(doc, |_vm, d| Ok(live_elem_sibling(d, id, true)))
        }
        "nextElementSibling" => {
            vm.with_doc_ref(doc, |_vm, d| Ok(live_elem_sibling(d, id, false)))
        }
        "childElementCount" => {
            let count = vm.with_doc_ref(doc, |_vm, d| {
                Ok(d.node(id).map_or(0, |n| {
                    n.children.iter().filter(|&&c| d.element(c).is_some()).count()
                }))
            })?;
            Ok(JsWord::from_int(count as i32))
        }
        "slot" => {
            let val = vm.with_doc_ref(doc, |_vm, d| {
                Ok(d.get_attr(id, "slot").unwrap_or("").to_string())
            })?;
            Ok(vm.alloc_str(val))
        }
        "innerText" => {
            let txt = vm.with_doc_ref(doc, |_vm, d| Ok(d.text_content(id)))?;
            Ok(vm.alloc_str(txt))
        }
        "namespaceURI" => {
            let is_el = vm.with_doc_ref(doc, |_vm, d| Ok(d.element(id).is_some()))?;
            if is_el {
                Ok(vm.alloc_str("http://www.w3.org/1999/xhtml".to_string()))
            } else {
                Ok(JsWord::NULL)
            }
        }
        _ => {
            let sym = vm.syms.intern(prop);
            vm.get_prop_non_obj(recv, sym, doc)
        }
    }
}

fn serialize_detached_outer_html(vm: &mut RegVm, oid: u32) -> JsWord {
    let tag = get_obj_str_prop(vm, oid, "localName")
        .or_else(|| get_obj_str_prop(vm, oid, "tagName").map(|t| t.to_ascii_lowercase()));
    let Some(local) = tag else {
        return JsWord::UNDEFINED;
    };
    let inner = get_obj_str_prop(vm, oid, "innerHTML").unwrap_or_default();
    let attrs = read_kv_entries(vm, oid, KEY_WEB_ATTRS);
    let mut out = String::with_capacity(local.len() * 2 + inner.len() + 8);
    out.push('<');
    out.push_str(&local);
    for (k, v) in attrs {
        out.push(' ');
        out.push_str(&k);
        out.push_str("=\"");
        out.push_str(&v);
        out.push('"');
    }
    out.push('>');
    out.push_str(&inner);
    out.push_str("</");
    out.push_str(&local);
    out.push('>');
    vm.alloc_str(out)
}

fn detached_attr_or_empty(vm: &mut RegVm, oid: u32, attr: &str) -> JsWord {
    let val = read_kv_entries(vm, oid, KEY_WEB_ATTRS)
        .into_iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(attr))
        .map(|(_, v)| v)
        .unwrap_or_default();
    vm.alloc_str(val)
}

fn get_detached_node_prop(
    vm: &mut RegVm,
    oid: u32,
    kind: &str,
    prop: &str,
) -> Result<JsWord, JsTrap> {
    if matches!(kind, "HTMLAnchorElement" | "HTMLAreaElement") && is_url_utils_prop(prop) {
        return Ok(get_detached_anchor_url_prop(vm, oid, prop));
    }
    if let Some(v) = vm.get_obj_prop_by_name(oid, prop) {
        return Ok(v);
    }
    let is_elem = (kind.starts_with("HTML")
        && !matches!(kind, "HTMLCollection" | "HTMLDocument"))
        || kind.starts_with("SVG")
        || matches!(kind, "Element" | "MathMLElement");
    let is_doc_or_sr = matches!(kind, "Document" | "HTMLDocument" | "XMLDocument" | "ShadowRoot");
    let v = match prop {
        "childElementCount" => {
            let n = vm
                .get_obj_prop_by_name(oid, "children")
                .and_then(|w| w.as_arr_id())
                .and_then(|aid| vm.arrays.get(aid as usize))
                .map_or(0, Vec::len);
            JsWord::from_int(n as i32)
        }
        "firstElementChild" => vm
            .get_obj_prop_by_name(oid, "children")
            .and_then(|w| w.as_arr_id())
            .and_then(|aid| vm.arrays.get(aid as usize))
            .and_then(|a| a.first().copied())
            .unwrap_or(JsWord::NULL),
        "lastElementChild" => vm
            .get_obj_prop_by_name(oid, "children")
            .and_then(|w| w.as_arr_id())
            .and_then(|aid| vm.arrays.get(aid as usize))
            .and_then(|a| a.last().copied())
            .unwrap_or(JsWord::NULL),
        "localName" => match get_obj_str_prop(vm, oid, "tagName") {
            Some(t) => vm.alloc_str(t.to_ascii_lowercase()),
            None => JsWord::UNDEFINED,
        },
        "namespaceURI" if is_elem => {
            vm.alloc_str("http://www.w3.org/1999/xhtml".to_string())
        }
        "innerText" => vm
            .get_obj_prop_by_name(oid, "textContent")
            .unwrap_or_else(|| vm.alloc_str(String::new())),
        "textContent" => vm
            .get_obj_prop_by_name(oid, "data")
            .unwrap_or_else(|| {
                if matches!(kind, "Document" | "HTMLDocument" | "XMLDocument") {
                    JsWord::NULL
                } else {
                    vm.alloc_str(String::new())
                }
            }),
        "nodeValue" => vm.get_obj_prop_by_name(oid, "data").unwrap_or(JsWord::NULL),
        "innerHTML" if is_elem => vm.alloc_str(String::new()),
        "outerHTML" if is_elem => serialize_detached_outer_html(vm, oid),
        "id" | "slot" | "title" if is_elem => detached_attr_or_empty(vm, oid, prop),
        "className" if is_elem => detached_attr_or_empty(vm, oid, "class"),
        "hidden" if is_elem => {
            let has = read_kv_entries(vm, oid, KEY_WEB_ATTRS)
                .iter()
                .any(|(k, _)| k.eq_ignore_ascii_case("hidden"));
            JsWord::from_bool(has)
        }
        "tabIndex" if is_elem => JsWord::from_int(0),
        "activeElement" | "fullscreenElement" | "pointerLockElement" if is_doc_or_sr => {
            JsWord::NULL
        }
        "styleSheets" | "adoptedStyleSheets" if is_doc_or_sr => vm.alloc_arr(Vec::new())?,
        "host" if kind == "ShadowRoot" => JsWord::NULL,
        "mode" if kind == "ShadowRoot" => vm.alloc_str("open".to_string()),
        "delegatesFocus" if kind == "ShadowRoot" => JsWord::FALSE,
        "slotAssignment" if kind == "ShadowRoot" => vm.alloc_str("named".to_string()),
        "isConnected" => JsWord::FALSE,
        "ownerDocument" => {
            if matches!(kind, "Document" | "HTMLDocument" | "XMLDocument") {
                JsWord::NULL
            } else {
                JsWord::from_host(HostBuiltin::Document)
            }
        }
        "parentNode" | "parentElement" | "firstChild" | "lastChild" | "previousSibling"
        | "nextSibling" | "previousElementSibling" | "nextElementSibling"
        | "shadowRoot" => JsWord::NULL,
        "childNodes" | "children" => vm.alloc_arr(Vec::new())?,
        _ => {
            if is_elem {
                let attrs = read_kv_entries(vm, oid, KEY_WEB_ATTRS);
                let base = vm.page_url.clone();
                if let Some(rv) =
                    super::webidl_reflect::reflect_get_attrs(&attrs, kind, prop, Some(&base))
                {
                    return Ok(match rv {
                        super::webidl_reflect::ReflectVal::Str(s) => vm.alloc_str(s),
                        super::webidl_reflect::ReflectVal::Bool(b) => JsWord::from_bool(b),
                        super::webidl_reflect::ReflectVal::Long(n) => JsWord::from_int(n),
                        super::webidl_reflect::ReflectVal::ULong(n) => {
                            JsWord::from_num(f64::from(n))
                        }
                    });
                }
            }
            JsWord::UNDEFINED
        }
    };
    Ok(v)
}

/// Dispatches a WebIDL DOM prototype getter invocation (`args = [this]`).
pub(crate) fn dispatch_dom_proto_get(
    vm: &mut RegVm,
    prop: &str,
    args: &[JsWord],
    doc: Option<&Document>,
) -> Result<JsWord, JsTrap> {
    let recv = args.first().copied().unwrap_or(JsWord::UNDEFINED);
    if let Some(eid) = recv.as_elem_id() {
        return get_elem_extra_prop(vm, recv, eid, prop, doc);
    }
    if recv.as_host() == Some(HostBuiltin::Document) {
        return get_host_doc_prop(vm, recv, prop, doc);
    }
    if let Some(oid) = recv.as_obj_id() {
        if let Some(kind) = get_obj_str_prop(vm, oid, KEY_KIND) {
            if kind == "URL" {
                return get_url_prop(vm, oid, prop);
            }
            if is_detached_dom_kind(&kind) {
                return get_detached_node_prop(vm, oid, &kind, prop);
            }
        }
    }
    Err(JsTrap::TypeError("Illegal invocation".to_string()))
}

fn set_detached_node_prop(
    vm: &mut RegVm,
    recv: JsWord,
    oid: u32,
    kind: &str,
    prop: &str,
    val: JsWord,
    doc: Option<&mut Document>,
) -> Result<(), JsTrap> {
    if matches!(kind, "HTMLAnchorElement" | "HTMLAreaElement") && is_url_utils_prop(prop) {
        return set_detached_anchor_url_prop(vm, recv, oid, prop, val, doc);
    }
    let set_slot = |vm: &mut RegVm, k: &str, v: JsWord| -> Result<(), JsTrap> {
        let sym = vm.syms.intern(k);
        vm.set_obj_slot_sym(oid, sym, v)
    };
    if prop == "adoptedStyleSheets"
        && matches!(kind, "Document" | "HTMLDocument" | "XMLDocument" | "ShadowRoot")
    {
        let _ = super::webapi_cssom::extract_adopted_sheet_texts(vm, val)?;
        return set_slot(vm, prop, val);
    }
    let is_char_data = matches!(
        kind,
        "Text" | "Comment" | "CDATASection" | "ProcessingInstruction"
    );
    if is_char_data && matches!(prop, "data" | "nodeValue" | "textContent") {
        let s = if val.is_nullish() { String::new() } else { vm.format_word(val) };
        let len = s.encode_utf16().count() as i32;
        let sw = vm.alloc_str(s);
        set_slot(vm, "data", sw)?;
        set_slot(vm, "nodeValue", sw)?;
        set_slot(vm, "textContent", sw)?;
        set_slot(vm, "length", JsWord::from_int(len))?;
        return Ok(());
    }
    if prop == "nodeValue" {
        return Ok(());
    }
    if prop == "textContent"
        && matches!(
            kind,
            "Element" | "HTMLElement" | "HTMLAnchorElement" | "HTMLAreaElement"
                | "DocumentFragment" | "ShadowRoot"
        )
    {
        let s = if val.is_nullish() { String::new() } else { vm.format_word(val) };
        let sw = vm.alloc_str(s.clone());
        set_slot(vm, "textContent", sw)?;
        let mut nodes = Vec::new();
        if !s.is_empty() {
            let tw = alloc_web_obj(vm, "Text", "Text")?;
            let _ = init_char_data_common(vm, tw, "Text", "#text", 3, &[sw])?;
            if let Some(toid) = tw.as_obj_id() {
                let p_sym = vm.syms.intern("parentNode");
                vm.set_obj_slot_sym(toid, p_sym, recv)?;
            }
            nodes.push(tw);
        }
        let first = nodes.first().copied().unwrap_or(JsWord::NULL);
        let last = nodes.last().copied().unwrap_or(JsWord::NULL);
        if let Some(aid) = vm.get_obj_prop_by_name(oid, "childNodes").and_then(|w| w.as_arr_id()) {
            if let Some(arr) = vm.arrays.get_mut(aid as usize) {
                *arr = nodes;
            }
        }
        if let Some(aid) = vm.get_obj_prop_by_name(oid, "children").and_then(|w| w.as_arr_id()) {
            if let Some(arr) = vm.arrays.get_mut(aid as usize) {
                arr.clear();
            }
        }
        set_slot(vm, "firstChild", first)?;
        set_slot(vm, "lastChild", last)?;
        return Ok(());
    }
    set_slot(vm, prop, val)
}

pub(crate) fn set_live_elem_proto_prop(
    vm: &mut RegVm,
    eid: u32,
    prop: &str,
    val: JsWord,
    mut doc: Option<&mut Document>,
) -> Result<(), JsTrap> {
    let id = eid as usize;
    let recv = JsWord::from_elem_id(eid);
    vm.check_prop_write_guard_val(recv, prop, val)?;
    let (is_anchor, is_shadow, is_comment, is_text) = {
        let d = doc.as_deref().unwrap_or(&vm.detached_dom);
        (
            d.element(id).is_some_and(|e| matches!(e.tag.as_str(), "a" | "area")),
            d.is_shadow_root(id),
            d.is_comment(id),
            matches!(
                d.node(id).map(|n| &n.kind),
                Some(crate::html_dom::NodeKind::Text(_))
            ),
        )
    };
    if is_url_utils_prop(prop) && is_anchor {
        if prop == "origin" {
            return Ok(());
        }
        let raw = vm.to_string_word(val, doc.as_deref_mut())?;
        vm.with_doc_mut(doc, |vm, d| {
            let cur_raw = d.get_attr(id, "href").unwrap_or("");
            if let Some(next_href) = compute_anchor_updated_href(&vm.page_url, cur_raw, prop, &raw)
            {
                let _ = d.set_attr(id, "href", &next_href);
            }
            Ok(())
        })?;
        return Ok(());
    }
    match prop {
        "adoptedStyleSheets" => {
            if is_shadow {
                let sheets = super::webapi_cssom::extract_adopted_sheet_texts(vm, val)?;
                let oid = vm.ensure_elem_expando_oid(eid)?;
                let sym = vm.syms.intern("adoptedStyleSheets");
                vm.set_obj_slot_sym(oid, sym, val)?;
                vm.with_doc_mut(doc, |_vm, d| {
                    d.set_shadow_adopted_stylesheets(id, sheets);
                    Ok(())
                })?;
            }
        }
        "slot" => {
            let s = if val.is_nullish() {
                String::new()
            } else {
                vm.to_string_word(val, doc.as_deref_mut())?
            };
            vm.with_doc_mut(doc, |_vm, d| {
                let _ = d.set_attr(id, "slot", &s);
                Ok(())
            })?;
        }
        "innerText" | "textContent" => {
            let s = if prop == "innerText" && val.is_nullish() {
                String::new()
            } else {
                vm.to_string_word(val, doc.as_deref_mut())?
            };
            vm.with_doc_mut(doc, |_vm, d| {
                let _ = d.set_text_content_fast(id, &s);
                Ok(())
            })?;
        }
        "innerHTML" => {
            let s = vm.to_string_word(val, doc.as_deref_mut())?;
            vm.with_doc_mut(doc, |_vm, d| {
                let _ = d.set_inner_html(id, &s)?;
                Ok(())
            })?;
        }
        "id" | "title" => {
            let s = vm.to_string_word(val, doc.as_deref_mut())?;
            vm.with_doc_mut(doc, |_vm, d| {
                let _ = d.set_attr(id, prop, &s);
                Ok(())
            })?;
        }
        "className" => {
            let s = vm.to_string_word(val, doc.as_deref_mut())?;
            vm.with_doc_mut(doc, |_vm, d| {
                let _ = d.set_attr(id, "class", &s);
                Ok(())
            })?;
        }
        "hidden" => {
            let b = vm.is_truthy(val);
            vm.with_doc_mut(doc, |_vm, d| {
                if b {
                    let _ = d.set_attr(id, "hidden", "");
                } else {
                    let _ = d.remove_attr(id, "hidden");
                }
                Ok(())
            })?;
        }
        "tabIndex" => {
            let n = vm.to_num(val);
            let iv = if n.is_finite() { n.trunc() } else { 0.0 };
            let oid = vm.ensure_elem_expando_oid(eid)?;
            let sym = vm.syms.intern("tabIndex");
            vm.set_obj_slot_sym(oid, sym, JsWord::from_num(iv))?;
            vm.with_doc_mut(doc, |_vm, d| {
                let _ = d.set_attr(id, "tabindex", &format!("{}", iv as i64));
                Ok(())
            })?;
        }
        "data" | "nodeValue" => {
            if is_comment || is_text {
                let s = if val == JsWord::NULL {
                    String::new()
                } else {
                    vm.to_string_word(val, doc.as_deref_mut())?
                };
                vm.with_doc_mut(doc, |_vm, d| {
                    if is_comment {
                        let _ = d.set_comment_data(id, &s);
                    } else {
                        let _ = d.set_text_content_fast(id, &s);
                    }
                    Ok(())
                })?;
            }
        }
        _ => {
            if prop.eq_ignore_ascii_case("src") {
                let s = vm.to_string_word(val, doc.as_deref_mut())?;
                vm.with_doc_mut(doc.as_deref_mut(), |_vm, d| {
                    let _ = d.set_attr(id, "src", &s);
                    Ok(())
                })?;
                super::webapi_media::on_media_src_assigned(vm, id, &s, doc)?;
            } else {
                let iface = super::reg_webapi::webapi_elem_iface_name(vm, eid, doc.as_deref());
                let _ = super::webidl_reflect::reflect_set_word(vm, eid, iface, prop, val, doc)?;
            }
        }
    }
    Ok(())
}

/// Dispatches a WebIDL DOM prototype setter invocation (`args = [this, val]`).
pub(crate) fn dispatch_dom_proto_set(
    vm: &mut RegVm,
    prop: &str,
    args: &[JsWord],
    doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    let recv = args.first().copied().unwrap_or(JsWord::UNDEFINED);
    let val = args.get(1).copied().unwrap_or(JsWord::UNDEFINED);
    if let Some(eid) = recv.as_elem_id() {
        set_live_elem_proto_prop(vm, eid, prop, val, doc)?;
        return Ok(JsWord::UNDEFINED);
    }
    if recv.as_host() == Some(HostBuiltin::Document) {
        if matches!(prop, "nodeValue" | "textContent") {
            return Ok(JsWord::UNDEFINED);
        }
        let sym = vm.syms.intern(prop);
        let _ = crate::reg_intrinsics::set_non_obj_prop(vm, recv, sym, val, doc)?;
        return Ok(JsWord::UNDEFINED);
    }
    if let Some(oid) = recv.as_obj_id() {
        if let Some(kind) = get_obj_str_prop(vm, oid, KEY_KIND) {
            if kind == "URL" {
                set_url_prop(vm, recv, oid, prop, val, doc)?;
                return Ok(JsWord::UNDEFINED);
            }
            if is_detached_dom_kind(&kind) {
                set_detached_node_prop(vm, recv, oid, &kind, prop, val, doc)?;
                return Ok(JsWord::UNDEFINED);
            }
        }
    }
    Err(JsTrap::TypeError("Illegal invocation".to_string()))
}

/// Deep-clones a detached `ObjId` DOM node (used by `cloneNode` and `importNode`).
pub(crate) fn clone_detached_dom_node(
    vm: &mut RegVm,
    oid: u32,
    deep: bool,
    depth: usize,
) -> Result<JsWord, JsTrap> {
    if depth >= 64 {
        return Err(JsTrap::CallDepthExceeded);
    }
    let kind = get_obj_str_prop(vm, oid, KEY_KIND).unwrap_or_else(|| "HTMLElement".to_string());
    let obj = alloc_web_obj(vm, &kind, &kind)?;
    if matches!(kind.as_str(), "Text" | "Comment") {
        let dw = vm
            .get_obj_prop_by_name(oid, "data")
            .unwrap_or_else(|| vm.alloc_str(String::new()));
        if kind == "Text" {
            return unwrap_webapi_obj_proto(
                init_char_data_common(vm, obj, "Text", "#text", 3, &[dw]),
                "cloneNode",
            )
            .map(|opt| opt.unwrap_or(obj));
        }
        return unwrap_webapi_obj_proto(
            init_char_data_common(vm, obj, "Comment", "#comment", 8, &[dw]),
            "cloneNode",
        )
        .map(|opt| opt.unwrap_or(obj));
    }
    let _ = init_web_kind(vm, obj, &kind)?;
    for k in ["tagName", "nodeName", "localName", "id", "className"] {
        if let Some(v) = vm.get_obj_prop_by_name(oid, k) {
            set_own_prop_slot(vm, obj, k, v)?;
        }
    }
    let attrs = read_kv_entries(vm, oid, KEY_WEB_ATTRS);
    if !attrs.is_empty() {
        if let Some(coid) = obj.as_obj_id() {
            write_kv_entries(vm, obj, coid, KEY_WEB_ATTRS, &attrs, true)?;
        }
    }
    if deep {
        let kids = vm
            .get_obj_prop_by_name(oid, "childNodes")
            .and_then(|w| w.as_arr_id())
            .and_then(|aid| vm.arrays.get(aid as usize))
            .cloned()
            .unwrap_or_default();
        let mut cloned_kids = Vec::with_capacity(kids.len());
        let mut cloned_elems = Vec::with_capacity(kids.len());
        let mut prev_w = JsWord::NULL;
        for kw in kids {
            let ck = if let Some(koid) = kw.as_obj_id() {
                clone_detached_dom_node(vm, koid, true, depth + 1)?
            } else {
                kw
            };
            if let Some(ck_oid) = ck.as_obj_id() {
                set_own_prop_slot(vm, ck, "parentNode", obj)?;
                let is_el = vm
                    .get_obj_prop_by_name(ck_oid, "nodeType")
                    .and_then(|w| w.as_int())
                    == Some(1);
                if is_el {
                    cloned_elems.push(ck);
                }
                set_own_prop_slot(vm, ck, "previousSibling", prev_w)?;
                set_own_prop_slot(vm, ck, "nextSibling", JsWord::NULL)?;
                if prev_w.as_obj_id().is_some() {
                    set_own_prop_slot(vm, prev_w, "nextSibling", ck)?;
                }
                prev_w = ck;
            }
            cloned_kids.push(ck);
        }
        if let Some(coid) = obj.as_obj_id() {
            if let Some(aid) =
                vm.get_obj_prop_by_name(coid, "childNodes").and_then(|w| w.as_arr_id())
            {
                if let Some(arr) = vm.arrays.get_mut(aid as usize) {
                    *arr = cloned_kids.clone();
                }
            }
            if let Some(aid) =
                vm.get_obj_prop_by_name(coid, "children").and_then(|w| w.as_arr_id())
            {
                if let Some(arr) = vm.arrays.get_mut(aid as usize) {
                    *arr = cloned_elems;
                }
            }
        }
        let first = cloned_kids.first().copied().unwrap_or(JsWord::NULL);
        let last = cloned_kids.last().copied().unwrap_or(JsWord::NULL);
        set_own_prop_slot(vm, obj, "firstChild", first)?;
        set_own_prop_slot(vm, obj, "lastChild", last)?;
    }
    Ok(obj)
}
