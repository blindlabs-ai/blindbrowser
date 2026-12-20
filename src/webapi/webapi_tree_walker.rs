//! WHATWG `TreeWalker` traversal and `NodeFilter` predicate evaluation.

use super::webapi_events::alloc_web_obj;
use crate::html_dom::Document;
use crate::nanbox::{HostBuiltin, JsWord};
use crate::reg_vm::RegVm;
use crate::zero_js_ast::JsTrap;

const TW_SLOT_KEYS: &[(&str, &str)] = &[
    ("root", "\x01tw_root"),
    ("currentNode", "\x01tw_currentNode"),
    ("whatToShow", "\x01tw_whatToShow"),
    ("filter", "\x01tw_filter"),
];

pub(super) fn tw_slot_key(prop: &str) -> Option<&'static str> {
    TW_SLOT_KEYS.iter().find(|&&(k, _)| k == prop).map(|&(_, v)| v)
}

pub(super) fn get_tw_slot(vm: &RegVm, oid: u32, prop: &str) -> Option<JsWord> {
    tw_slot_key(prop)
        .and_then(|k| vm.get_obj_prop_by_name(oid, k))
        .or_else(|| vm.get_obj_prop_by_name(oid, prop))
}

pub(crate) fn make_tree_walker(
    vm: &mut RegVm,
    args: &[JsWord],
    _doc: Option<&Document>,
) -> Result<JsWord, JsTrap> {
    let root = args.first().copied().unwrap_or(JsWord::NULL);
    let what = match args.get(1).copied() {
        None | Some(JsWord::UNDEFINED) => u32::MAX,
        Some(w) => w.as_int().map_or_else(|| vm.to_num(w) as i64 as u32, |i| i as u32),
    };
    let filter = args.get(2).copied().unwrap_or(JsWord::NULL);
    let obj = alloc_web_obj(vm, "TreeWalker", "TreeWalker")?;
    for (k, v) in [
        ("\x01tw_root", root),
        ("\x01tw_currentNode", root),
        ("\x01tw_whatToShow", JsWord::from_num(f64::from(what))),
        ("\x01tw_filter", filter),
    ] {
        vm.set_own_slot_name(obj, k, v)?;
    }
    Ok(obj)
}

fn tw_resolve_node_id(vm: &RegVm, w: JsWord, d: &Document) -> Option<usize> {
    if let Some(eid) = w.as_elem_id() {
        return Some(eid as usize);
    }
    if w.as_host() == Some(HostBuiltin::Document) {
        return Some(d.root);
    }
    if let Some(oid) = w.as_obj_id() {
        return vm
            .get_obj_prop_by_name(oid, "documentElement")
            .and_then(|e| e.as_elem_id())
            .map(|e| e as usize);
    }
    None
}

fn tw_sibling_of(d: &Document, id: usize, forward: bool) -> Option<usize> {
    let pid = d.node(id)?.parent?;
    let children = &d.node(pid)?.children;
    let pos = children.iter().position(|&c| c == id)?;
    if forward {
        children.get(pos + 1).copied()
    } else {
        pos.checked_sub(1).and_then(|i| children.get(i)).copied()
    }
}

pub(crate) fn tw_node_word(id: usize, root_id: usize, root_word: JsWord) -> JsWord {
    if id == root_id && !root_word.is_nullish() {
        root_word
    } else {
        JsWord::from_elem_id(id as u32)
    }
}

pub(crate) fn tw_filter_res(
    vm: &mut RegVm,
    what_to_show: u32,
    filter: JsWord,
    doc: &mut Option<&mut Document>,
    id: usize,
    root_id: usize,
    root_word: JsWord,
) -> Result<i32, JsTrap> {
    let mask = {
        let d = doc.as_deref().unwrap_or(&vm.detached_dom);
        let ntype: u32 = if d.element(id).is_some() {
            1
        } else if d.is_comment(id) {
            8
        } else if d.is_document_fragment(id) || d.is_shadow_root(id) {
            11
        } else if d.is_document_node(id) {
            9
        } else {
            3
        };
        1u32 << (ntype - 1)
    };
    if (what_to_show & mask) == 0 {
        return Ok(3);
    }
    if filter.is_nullish() {
        return Ok(1);
    }
    let nw = tw_node_word(id, root_id, root_word);
    let res = if filter.as_obj_id().is_some() {
        let cb = vm.get_prop_by_name_val(filter, "acceptNode", doc.as_deref_mut())?;
        if cb.is_nullish() {
            return Err(JsTrap::TypeError(
                "NodeFilter object must have a callable acceptNode method".to_string(),
            ));
        }
        vm.call_word(cb, filter, &[nw], doc.as_deref_mut())?
    } else {
        vm.call_word(filter, JsWord::UNDEFINED, &[nw], doc.as_deref_mut())?
    };
    let num = vm.to_num(res);
    let code = if num.is_finite() { (num.trunc() as i64) as u16 } else { 0 };
    Ok(i32::from(code))
}

#[derive(Clone, Copy)]
enum TwStepMode {
    NextNode,
    Child { forward: bool },
    Sibling { forward: bool },
}

fn tw_step_filtered(
    vm: &mut RegVm,
    what: u32,
    filter: JsWord,
    doc: &mut Option<&mut Document>,
    cur_id: usize,
    root_id: usize,
    root_w: JsWord,
    mode: TwStepMode,
) -> Result<Option<usize>, JsTrap> {
    let (is_next, forward, mut enter_child, stop_id) = match mode {
        TwStepMode::NextNode => (true, true, true, root_id),
        TwStepMode::Child { forward } => (false, forward, true, cur_id),
        TwStepMode::Sibling { forward } => {
            if cur_id == root_id {
                return Ok(None);
            }
            (false, forward, false, root_id)
        }
    };
    let mut n = cur_id;
    for _ in 0..8_192 {
        let next_step = {
            let d = doc.as_deref().unwrap_or(&vm.detached_dom);
            let child = if enter_child {
                d.node(n).and_then(|nd| {
                    if forward { nd.children.first() } else { nd.children.last() }.copied()
                })
            } else {
                None
            };
            if let Some(c) = child {
                Some((c, true))
            } else if n == stop_id {
                return Ok(None);
            } else if let Some(sib) = tw_sibling_of(d, n, forward) {
                Some((sib, true))
            } else {
                d.node(n).and_then(|nd| nd.parent).map(|p| (p, false))
            }
        };
        let Some((cand, check)) = next_step else {
            return Ok(None);
        };
        if !is_next && !check {
            if cand == stop_id {
                return Ok(None);
            }
            if matches!(mode, TwStepMode::Sibling { .. })
                && tw_filter_res(vm, what, filter, doc, cand, root_id, root_w)? == 1
            {
                return Ok(None);
            }
        }
        n = cand;
        if check {
            let r = tw_filter_res(vm, what, filter, doc, n, root_id, root_w)?;
            if r == 1 {
                return Ok(Some(n));
            }
            enter_child = if is_next { r != 2 } else { r == 3 };
        } else {
            enter_child = false;
        }
    }
    Ok(None)
}

fn tw_prev_node(
    vm: &mut RegVm,
    what: u32,
    filter: JsWord,
    doc: &mut Option<&mut Document>,
    cur_id: usize,
    root_id: usize,
    root_w: JsWord,
) -> Result<Option<usize>, JsTrap> {
    let mut n = cur_id;
    let mut climbing = true;
    for _ in 0..8_192 {
        if !climbing {
            let last_opt = doc
                .as_deref()
                .unwrap_or(&vm.detached_dom)
                .node(n)
                .and_then(|nd| nd.children.last().copied());
            if let Some(last) = last_opt {
                let r = tw_filter_res(vm, what, filter, doc, last, root_id, root_w)?;
                n = last;
                if r == 2 {
                    climbing = true;
                    continue;
                }
                let has_kids = doc
                    .as_deref()
                    .unwrap_or(&vm.detached_dom)
                    .node(n)
                    .is_some_and(|nd| !nd.children.is_empty());
                if has_kids {
                    continue;
                }
                if r == 1 {
                    return Ok(Some(n));
                }
                climbing = true;
                continue;
            }
        }
        if n == root_id {
            return Ok(None);
        }
        let sib_opt = tw_sibling_of(doc.as_deref().unwrap_or(&vm.detached_dom), n, false);
        if let Some(sib) = sib_opt {
            let r = tw_filter_res(vm, what, filter, doc, sib, root_id, root_w)?;
            n = sib;
            if r == 2 {
                climbing = true;
                continue;
            }
            let has_kids = doc
                .as_deref()
                .unwrap_or(&vm.detached_dom)
                .node(n)
                .is_some_and(|nd| !nd.children.is_empty());
            if has_kids {
                climbing = false;
                continue;
            }
            if r == 1 {
                return Ok(Some(n));
            }
            climbing = true;
            continue;
        }
        let p_opt = doc
            .as_deref()
            .unwrap_or(&vm.detached_dom)
            .node(n)
            .and_then(|nd| nd.parent);
        let Some(p) = p_opt else {
            return Ok(None);
        };
        if p == root_id {
            return Ok(None);
        }
        n = p;
        let r = tw_filter_res(vm, what, filter, doc, n, root_id, root_w)?;
        if r == 1 {
            return Ok(Some(n));
        }
        climbing = true;
    }
    Ok(None)
}

fn tw_parent(
    vm: &mut RegVm,
    what: u32,
    filter: JsWord,
    doc: &mut Option<&mut Document>,
    cur_id: usize,
    root_id: usize,
    root_w: JsWord,
) -> Result<Option<usize>, JsTrap> {
    let mut n = cur_id;
    for _ in 0..8_192 {
        if n == root_id {
            return Ok(None);
        }
        let Some(p) = doc
            .as_deref()
            .unwrap_or(&vm.detached_dom)
            .node(n)
            .and_then(|nd| nd.parent)
        else {
            return Ok(None);
        };
        n = p;
        let r = tw_filter_res(vm, what, filter, doc, n, root_id, root_w)?;
        if r == 1 {
            return Ok(Some(n));
        }
    }
    Ok(None)
}

pub(super) fn call_tree_walker_method(
    vm: &mut RegVm,
    recv: JsWord,
    oid: u32,
    name: &str,
    _args: &[JsWord],
    mut doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    let root_w = get_tw_slot(vm, oid, "root").unwrap_or(JsWord::NULL);
    let cur_w = get_tw_slot(vm, oid, "currentNode").unwrap_or(root_w);
    let what = get_tw_slot(vm, oid, "whatToShow")
        .and_then(|w| w.as_int().map(|i| i as u32).or_else(|| w.as_f64().map(|f| f as i64 as u32)))
        .unwrap_or(u32::MAX);
    let filter = get_tw_slot(vm, oid, "filter").unwrap_or(JsWord::NULL);
    let (cur_id_opt, root_id_opt) = {
        let d = doc.as_deref().unwrap_or(&vm.detached_dom);
        (tw_resolve_node_id(vm, cur_w, d), tw_resolve_node_id(vm, root_w, d))
    };
    let (Some(cur_id), Some(root_id)) = (cur_id_opt, root_id_opt) else {
        return match name {
            "nextNode" | "previousNode" | "firstChild" | "lastChild" | "parentNode"
            | "nextSibling" | "previousSibling" => Ok(JsWord::NULL),
            _ => Err(JsTrap::TypeError(format!("unknown TreeWalker.{name}"))),
        };
    };
    let next_id = match name {
        "nextNode" => tw_step_filtered(
            vm,
            what,
            filter,
            &mut doc,
            cur_id,
            root_id,
            root_w,
            TwStepMode::NextNode,
        )?,
        "previousNode" => tw_prev_node(vm, what, filter, &mut doc, cur_id, root_id, root_w)?,
        "firstChild" => tw_step_filtered(
            vm,
            what,
            filter,
            &mut doc,
            cur_id,
            root_id,
            root_w,
            TwStepMode::Child { forward: true },
        )?,
        "lastChild" => tw_step_filtered(
            vm,
            what,
            filter,
            &mut doc,
            cur_id,
            root_id,
            root_w,
            TwStepMode::Child { forward: false },
        )?,
        "nextSibling" => tw_step_filtered(
            vm,
            what,
            filter,
            &mut doc,
            cur_id,
            root_id,
            root_w,
            TwStepMode::Sibling { forward: true },
        )?,
        "previousSibling" => tw_step_filtered(
            vm,
            what,
            filter,
            &mut doc,
            cur_id,
            root_id,
            root_w,
            TwStepMode::Sibling { forward: false },
        )?,
        "parentNode" => tw_parent(vm, what, filter, &mut doc, cur_id, root_id, root_w)?,
        _ => return Err(JsTrap::TypeError(format!("unknown TreeWalker.{name}"))),
    };
    if let Some(nid) = next_id {
        let w = tw_node_word(nid, root_id, root_w);
        vm.set_own_slot_name(recv, "\x01tw_currentNode", w)?;
        Ok(w)
    } else {
        Ok(JsWord::NULL)
    }
}

