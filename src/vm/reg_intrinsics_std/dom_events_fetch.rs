use crate::constants::vm_sentinels::{KEY_EV_IMM_STOP, MAX_DOM_NODES};
use crate::html_dom::{Document, NodeId};
use crate::html_sanitize::is_blocked_tag;
use crate::nanbox::{HostBuiltin, JsWord};
use crate::reg_intrinsics::reg_webapi::{check_fetch_signal_aborted, make_headers_obj};
use crate::reg_vm::{NativeFn, RegEventBinding, RegVm};
use crate::zero_js_ast::JsTrap;
use crate::zero_js_dom::check_egress_url;

pub(crate) fn elems_to_arr(vm: &mut RegVm, ids: Vec<usize>) -> Result<JsWord, JsTrap> {
    vm.alloc_arr(
        ids.into_iter()
            .map(|id| JsWord::from_elem_id(id as u32))
            .collect(),
    )
}

pub(crate) fn doc_create_and_upgrade_element_opt(
    vm: &mut RegVm,
    mut doc: Option<&mut Document>,
    raw: &str,
    strip_ns_prefix: bool,
    allow_base: bool,
) -> Result<JsWord, JsTrap> {
    let elem_w = vm.with_doc_mut(doc.as_deref_mut(), |_vm, d| {
        doc_create_element_checked_opts(d, raw, strip_ns_prefix, allow_base)
    })?;
    let _ = crate::reg_intrinsics::reg_webapi::flush_ce_reactions_opt(vm, doc)?;
    Ok(elem_w)
}

pub(crate) fn doc_create_xml_element_checked(
    d: &mut Document,
    raw: &str,
    allow_base: bool,
) -> Result<JsWord, JsTrap> {
    let tag = validate_create_tag_with_policy(
        raw,
        false,
        allow_base,
        d.allow_dynamic_style,
        d.allow_airlocked_script_src,
    )?;
    if d.nodes.len() >= MAX_DOM_NODES {
        return Err(JsTrap::HeapLimitExceeded);
    }
    let id = d.create_element_raw(raw.trim(), true);
    if tag == "template" {
        let _ = d.ensure_template_content(id);
    }
    if tag == "script" {
        d.mark_js_created_script(id);
    }
    crate::html_dom::dom_shadow::upgrade_single_custom_element(d, id);
    Ok(JsWord::from_elem_id(id as u32))
}

fn doc_create_element_checked_opts(
    d: &mut Document,
    raw: &str,
    strip_ns_prefix: bool,
    allow_base: bool,
) -> Result<JsWord, JsTrap> {
    let tag = validate_create_tag_with_policy(
        raw,
        strip_ns_prefix,
        allow_base,
        d.allow_dynamic_style,
        d.allow_airlocked_script_src,
    )?;
    if d.nodes.len() >= crate::html_dom::dom_shadow::MAX_DOM_NODES {
        return Err(JsTrap::HeapLimitExceeded);
    }
    let id = d.create_element(&tag);
    if tag == "template" {
        let _ = d.ensure_template_content(id);
    }
    if tag == "script" {
        d.mark_js_created_script(id);
    }
    crate::html_dom::dom_shadow::upgrade_single_custom_element(d, id);
    Ok(JsWord::from_elem_id(id as u32))
}

pub(super) fn validate_create_tag_with_policy(
    raw: &str,
    strip_ns_prefix: bool,
    allow_base: bool,
    allow_style: bool,
    allow_script: bool,
) -> Result<String, JsTrap> {
    let local = if strip_ns_prefix {
        if let Some((pfx, l)) = raw.split_once(':') {
            if pfx.trim().is_empty() {
                return Err(JsTrap::TypeError(format!("disallowed element tag: {raw}")));
            }
            l
        } else {
            raw
        }
    } else {
        raw
    };
    let tag = local.trim().to_ascii_lowercase();
    let blocked = is_blocked_tag(&tag) && tag != "iframe" && !(allow_base && tag == "base");
    if tag.is_empty()
        || tag.len() > 128
        || !tag.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
        || blocked
        || (tag == "script" && !allow_script)
        || (tag == "style" && !allow_style)
    {
        return Err(JsTrap::TypeError(format!("disallowed element tag: {tag}")));
    }
    Ok(tag)
}

pub(crate) fn apply_char_data_method(
    vm: &RegVm,
    orig: &str,
    name: &str,
    args: &[JsWord],
) -> Result<(Option<String>, Option<String>), JsTrap> {
    let mut units: Vec<u16> = orig.encode_utf16().collect();
    let len = units.len();
    let check_off = |i: usize| -> Result<usize, JsTrap> {
        let n = args.get(i).map_or(0.0, |&w| vm.to_num(w));
        let u = if n.is_finite() && n >= 0.0 {
            n as usize
        } else {
            0
        };
        if u > len {
            return Err(JsTrap::TypeError("IndexSizeError".to_string()));
        }
        Ok(u)
    };
    let count_arg = |i: usize| -> usize {
        let n = args.get(i).map_or(0.0, |&w| vm.to_num(w));
        if n.is_finite() && n >= 0.0 {
            (n as usize).min(len)
        } else {
            0
        }
    };
    match name {
        "substringData" => {
            let off = check_off(0)?;
            let cnt = count_arg(1);
            let end = off.saturating_add(cnt).min(len);
            let sub = String::from_utf16_lossy(units.get(off..end).unwrap_or(&[]));
            Ok((None, Some(sub)))
        }
        "appendData" => {
            let add = args.first().map(|&w| vm.format_word(w)).unwrap_or_default();
            Ok((Some(format!("{orig}{add}")), None))
        }
        "insertData" => {
            let off = check_off(0)?;
            let add = args.get(1).map(|&w| vm.format_word(w)).unwrap_or_default();
            units.splice(off..off, add.encode_utf16());
            Ok((Some(String::from_utf16_lossy(&units)), None))
        }
        "deleteData" => {
            let off = check_off(0)?;
            let cnt = count_arg(1);
            let end = off.saturating_add(cnt).min(len);
            units.splice(off..end, std::iter::empty());
            Ok((Some(String::from_utf16_lossy(&units)), None))
        }
        "replaceData" => {
            let off = check_off(0)?;
            let cnt = count_arg(1);
            let end = off.saturating_add(cnt).min(len);
            let rep = args.get(2).map(|&w| vm.format_word(w)).unwrap_or_default();
            units.splice(off..end, rep.encode_utf16());
            Ok((Some(String::from_utf16_lossy(&units)), None))
        }
        _ => Err(JsTrap::TypeError(format!("unknown CharacterData.{name}"))),
    }
}

pub(crate) const KEY_EV_PATH: &str = "\x01ev_path";

fn parse_listener_opts(vm: &RegVm, opts: Option<JsWord>) -> (bool, bool) {
    let Some(w) = opts else {
        return (false, false);
    };
    if let Some(oid) = w.as_obj_id() {
        let capture = vm
            .get_obj_prop_by_name(oid, "capture")
            .is_some_and(|v| vm.is_truthy(v));
        let once = vm
            .get_obj_prop_by_name(oid, "once")
            .is_some_and(|v| vm.is_truthy(v));
        (capture, once)
    } else {
        (vm.is_truthy(w), false)
    }
}

pub(super) fn register_listener(
    vm: &mut RegVm,
    node_id: usize,
    event: &str,
    handler: JsWord,
    opts: Option<JsWord>,
) {
    let ev = event.trim().to_ascii_lowercase();
    if ev.is_empty() {
        return;
    }
    let resolved = if handler.as_func_id().is_some()
        || handler.as_nat_id().is_some()
        || handler.as_obj_id().is_some()
    {
        Some(handler)
    } else if let Some(sid) = handler.as_str_id() {
        let name = vm.strings.get(sid as usize).cloned().unwrap_or_default();
        let sym = vm.syms.intern(&name);
        vm.globals
            .get(&sym)
            .copied()
            .filter(|w| w.as_func_id().is_some() || w.as_nat_id().is_some())
    } else {
        None
    };
    let Some(fn_word) = resolved else {
        return;
    };
    let (capture, once) = parse_listener_opts(vm, opts);
    if !vm.listeners.iter().any(|b| {
        b.node_id == node_id && b.event == ev && b.handler == fn_word && b.capture == capture
    }) {
        vm.listeners.push(RegEventBinding {
            node_id,
            event: ev,
            handler: fn_word,
            capture,
            once,
        });
    }
}

pub(super) fn remove_listener(
    vm: &mut RegVm,
    node_id: usize,
    event: &str,
    handler: JsWord,
    opts: Option<JsWord>,
) {
    let ev = event.trim().to_ascii_lowercase();
    let (capture, _) = parse_listener_opts(vm, opts);
    vm.listeners.retain(|b| {
        !(b.node_id == node_id && b.event == ev && b.handler == handler && b.capture == capture)
    });
}

pub(crate) fn build_dom_event_path(
    doc: Option<&Document>,
    node_id: NodeId,
    composed: bool,
) -> Vec<(NodeId, NodeId)> {
    let Some(d) = doc else {
        return vec![(node_id, node_id)];
    };
    let mut path = Vec::new();
    let mut cur = Some(node_id);
    let mut retarget = node_id;
    let mut hops: usize = 0;
    while let Some(nid) = cur {
        if hops >= 512 || path.iter().any(|&(seen, _)| seen == nid) {
            break;
        }
        let Some(node) = d.node(nid) else {
            break;
        };
        path.push((nid, retarget));
        hops = hops.saturating_add(1);
        if let Some(parent) = node.parent {
            cur = Some(parent);
        } else if d.is_shadow_root(nid) {
            if composed {
                if let Some(host) = crate::html_dom::dom_shadow::shadow_host_of_node(d, nid) {
                    retarget = host;
                    cur = Some(host);
                } else {
                    cur = None;
                }
            } else {
                cur = None;
            }
        } else {
            cur = None;
        }
    }
    if path.is_empty() {
        path.push((node_id, node_id));
    }
    path
}

fn is_ev_prop_truthy(vm: &RegVm, ev: JsWord, prop: &str) -> bool {
    ev.as_obj_id()
        .and_then(|oid| vm.get_obj_prop_by_name(oid, prop))
        .is_some_and(|w| vm.is_truthy(w))
}

fn hop_event_word(nid: NodeId, target_id: NodeId, root_id: NodeId, target_w: JsWord) -> JsWord {
    if nid == target_id {
        target_w
    } else if nid == root_id {
        JsWord::from_host(HostBuiltin::Document)
    } else {
        JsWord::from_elem_id(nid as u32)
    }
}

fn invoke_event_hop(
    vm: &mut RegVm,
    hop_id: NodeId,
    target_id: NodeId,
    retarget_id: NodeId,
    root_id: NodeId,
    target_w: JsWord,
    ev: JsWord,
    ev_lower: &str,
    phase: i32,
    want_capture: Option<bool>,
    mut doc: Option<&mut Document>,
) -> Result<bool, JsTrap> {
    if ev.as_obj_id().is_some() {
        let hop_target = hop_event_word(retarget_id, target_id, root_id, target_w);
        let hop_current = hop_event_word(hop_id, target_id, root_id, target_w);
        let _ = vm.set_obj_prop_name(ev, "target", hop_target);
        let _ = vm.set_obj_prop_name(ev, "currentTarget", hop_current);
        let _ = vm.set_obj_prop_name(ev, "eventPhase", JsWord::from_int(phase));
    }
    let hop_current = hop_event_word(hop_id, target_id, root_id, target_w);
    let bindings: Vec<(JsWord, bool, bool)> = vm
        .listeners
        .iter()
        .filter(|b| {
            b.node_id == hop_id
                && b.event == ev_lower
                && want_capture.is_none_or(|c| b.capture == c)
        })
        .map(|b| (b.handler, b.capture, b.once))
        .collect();
    for (h, cap, once) in bindings {
        if is_ev_prop_truthy(vm, ev, KEY_EV_IMM_STOP) {
            return Ok(false);
        }
        if once {
            if let Some(pos) = vm.listeners.iter().position(|b| {
                b.node_id == hop_id && b.event == ev_lower && b.handler == h && b.capture == cap
            }) {
                vm.listeners.remove(pos);
            }
        }
        if h.as_obj_id().is_some() {
            let m = vm.get_prop_by_name_val(h, "handleEvent", doc.as_deref_mut())?;
            if m != JsWord::UNDEFINED {
                let _ = vm.call_word(m, h, &[ev], doc.as_deref_mut())?;
            }
        } else {
            let _ = vm.call_word(h, hop_current, &[ev], doc.as_deref_mut())?;
        }
        if is_ev_prop_truthy(vm, ev, KEY_EV_IMM_STOP) {
            return Ok(false);
        }
    }
    Ok(!is_ev_prop_truthy(vm, ev, "cancelBubble"))
}

pub(super) fn dispatch_dom_event(
    vm: &mut RegVm,
    node_id: usize,
    target: JsWord,
    ev: JsWord,
    mut doc: Option<&mut Document>,
) -> Result<bool, JsTrap> {
    let (ev_type, bubbles, composed) = if let Some(oid) = ev.as_obj_id() {
        let ty = vm
            .get_obj_prop_by_name(oid, "type")
            .map(|w| vm.format_word(w))
            .unwrap_or_default();
        let b = vm
            .get_obj_prop_by_name(oid, "bubbles")
            .is_some_and(|w| vm.is_truthy(w));
        let c = vm
            .get_obj_prop_by_name(oid, "composed")
            .is_some_and(|w| vm.is_truthy(w));
        (ty, b, c)
    } else {
        (vm.format_word(ev), false, false)
    };
    let ev_lower = ev_type.trim().to_ascii_lowercase();
    let (root_id, path) = {
        let d = doc.as_deref().unwrap_or(&vm.detached_dom);
        (d.root, build_dom_event_path(Some(d), node_id, composed))
    };
    if ev.as_obj_id().is_some() {
        let path_words: Vec<JsWord> = path
            .iter()
            .map(|&(nid, _)| hop_event_word(nid, node_id, root_id, target))
            .collect();
        if let Ok(pw) = vm.alloc_arr(path_words) {
            let _ = vm.set_obj_prop_name(ev, KEY_EV_PATH, pw);
        }
    }
    let mut run = || -> Result<(), JsTrap> {
        let mut keep_going = !is_ev_prop_truthy(vm, ev, "cancelBubble")
            && !is_ev_prop_truthy(vm, ev, KEY_EV_IMM_STOP);
        for &(hop_id, retarget_id) in path.iter().skip(1).rev() {
            if !keep_going {
                break;
            }
            keep_going = invoke_event_hop(
                vm,
                hop_id,
                node_id,
                retarget_id,
                root_id,
                target,
                ev,
                &ev_lower,
                1,
                Some(true),
                doc.as_deref_mut(),
            )?;
        }
        if keep_going {
            let (t_id, t_retarget) = path[0];
            keep_going = invoke_event_hop(
                vm,
                t_id,
                node_id,
                t_retarget,
                root_id,
                target,
                ev,
                &ev_lower,
                2,
                None,
                doc.as_deref_mut(),
            )?;
        }
        if bubbles && keep_going {
            for &(hop_id, retarget_id) in path.iter().skip(1) {
                if !keep_going {
                    break;
                }
                keep_going = invoke_event_hop(
                    vm,
                    hop_id,
                    node_id,
                    retarget_id,
                    root_id,
                    target,
                    ev,
                    &ev_lower,
                    3,
                    Some(false),
                    doc.as_deref_mut(),
                )?;
            }
        }
        Ok(())
    };
    let res = run();
    if ev.as_obj_id().is_some() {
        let _ = vm.set_obj_prop_name(ev, "currentTarget", JsWord::NULL);
        let _ = vm.set_obj_prop_name(ev, "eventPhase", JsWord::from_int(0));
        if let Ok(empty_path) = vm.alloc_arr(Vec::new()) {
            let _ = vm.set_obj_prop_name(ev, KEY_EV_PATH, empty_path);
        }
    }
    res?;
    Ok(!is_ev_prop_truthy(vm, ev, "defaultPrevented"))
}

pub(crate) fn check_url_hygiene(url: &str) -> Result<String, JsTrap> {
    let trimmed = url.trim();
    if trimmed.contains("tok_") || trimmed.to_ascii_lowercase().contains("tok_") {
        return Err(JsTrap::EgressBlocked(format!("secret_prefix:{trimmed}")));
    }
    if crate::zero_js_dom::url_has_path_smuggling(trimmed) {
        return Err(JsTrap::EgressBlocked(format!("path_smuggling:{trimmed}")));
    }
    if !(trimmed.starts_with("https://") || trimmed.starts_with("http://")) {
        return Err(JsTrap::EgressBlocked(format!("scheme_denied:{trimmed}")));
    }
    let clean = crate::webapi::webapi_url::canonicalize_http_url(trimmed)
        .unwrap_or_else(|| trimmed.to_string());
    Ok(clean)
}

pub(crate) fn url_origin(url: &str) -> Option<&str> {
    let trimmed = url.trim();
    let scheme_pos = trimmed.find("://")?;
    let after = trimmed.get(scheme_pos.saturating_add(3)..)?;
    let auth_len = after.find(['/', '?', '#']).unwrap_or(after.len());
    trimmed.get(..scheme_pos.saturating_add(3).saturating_add(auth_len))
}

pub(crate) fn resolve_page_url(base: &str, raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return base.to_string();
    }
    if trimmed.starts_with("http://")
        || trimmed.starts_with("https://")
        || trimmed.starts_with("javascript:")
        || trimmed.starts_with("vbscript:")
        || trimmed.starts_with("data:")
        || trimmed.starts_with("file:")
        || trimmed.starts_with("about:")
    {
        return trimmed.to_string();
    }
    if let Some(rest) = trimmed.strip_prefix("//") {
        let scheme = if base.trim().starts_with("http://") {
            "http:"
        } else {
            "https:"
        };
        return format!("{scheme}//{rest}");
    }
    let Some(origin) = url_origin(base) else {
        return trimmed.to_string();
    };
    if trimmed.starts_with('/') {
        return format!("{origin}{trimmed}");
    }
    let base_rest = base.trim().get(origin.len()..).unwrap_or("/");
    let path_only = base_rest.split(['?', '#']).next().unwrap_or("/");
    let dir = match path_only.rfind('/') {
        Some(pos) => path_only.get(..=pos).unwrap_or("/"),
        None => "/",
    };
    format!("{origin}{dir}{trimmed}")
}

pub(crate) fn eval_reg_fetch(vm: &mut RegVm, args: &[JsWord]) -> Result<JsWord, JsTrap> {
    let url = match args.first().copied() {
        Some(w) => vm.to_string_word(w, None)?,
        None => String::new(),
    };
    vm.egress_attempts.push(url.clone());
    let clean = check_egress_url(&url, &vm.policy.net)?;
    let body = vm
        .fixtures
        .get(&clean)
        .cloned()
        .unwrap_or_else(|| "OK".to_string());
    Ok(vm.alloc_str(body))
}

pub(crate) fn eval_reg_fetch_async(
    vm: &mut RegVm,
    args: &[JsWord],
    mut doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    let has_init_sig = args
        .get(1)
        .and_then(|w| w.as_obj_id())
        .and_then(|o| vm.get_obj_prop_by_name(o, "signal"))
        .is_some_and(|w| !w.is_nullish());
    let sig_holder = if has_init_sig {
        args.get(1).copied()
    } else {
        args.first().copied()
    };
    if let Some(reason) = check_fetch_signal_aborted(vm, sig_holder) {
        let rej = if reason == JsWord::UNDEFINED {
            vm.alloc_str("AbortError".to_string())
        } else {
            reason
        };
        return vm.make_rejected_promise(rej);
    }
    let raw = match args.first().copied() {
        Some(w) => match crate::reg_intrinsics::reg_webapi::extract_fetch_request_url(
            vm,
            w,
            doc.as_deref_mut(),
        )? {
            Some(u) => u,
            None => vm.to_string_word(w, doc.as_deref_mut())?,
        },
        None => String::new(),
    };
    if let Some(prom) = crate::reg_intrinsics::reg_webapi::try_eval_data_url_fetch(vm, &raw)? {
        return Ok(prom);
    }
    let clean = match crate::browser::canonical_url::CanonicalHttpUrl::resolve(&vm.page_url, &raw)
    {
        Ok(u) => {
            let s = u.into_string();
            vm.egress_attempts.push(s.clone());
            s
        }
        Err(trap) => {
            vm.egress_attempts
                .push(resolve_page_url(&vm.page_url, &raw));
            return Err(trap);
        }
    };
    let is_same_origin_fixture = (vm.fixtures.contains_key(&clean)
        || vm.fixtures.contains_key(&raw))
        && url_origin(&vm.page_url).is_some_and(|orig| url_origin(&clean) == Some(orig));
    if !vm.policy.net.allowed_hosts.is_empty()
        || (vm.fetch_hook.is_none()
            && !crate::reg_intrinsics::reg_webapi::is_async_fetch_mode(vm)
            && !is_same_origin_fixture)
    {
        let _ = check_egress_url(&clean, &vm.policy.net)?;
    }
    let body = if let Some(fix) = vm
        .fixtures
        .get(&clean)
        .or_else(|| vm.fixtures.get(&raw))
        .cloned()
    {
        fix
    } else if let Some(hook) = vm.fetch_hook.clone() {
        match (hook.0)(&clean) {
            Ok(b) => b,
            Err(err) => {
                let err_w = vm.alloc_str(err);
                return vm.make_rejected_promise(err_w);
            }
        }
    } else if crate::reg_intrinsics::reg_webapi::is_async_fetch_mode(vm) {
        return crate::reg_intrinsics::reg_webapi::queue_async_fetch_promise(
            vm,
            &clean,
            args.first().copied(),
            args.get(1).copied(),
            doc,
        );
    } else {
        let ew = vm.alloc_str("TypeError: Failed to fetch".to_string());
        return vm.make_rejected_promise(ew);
    };
    let ct = if body.trim_start().starts_with('{') || body.trim_start().starts_with('[') {
        "application/json"
    } else {
        "text/plain;charset=UTF-8"
    };
    let headers_w = make_headers_obj(vm, &[("content-type", ct)])?;
    let body_word = vm.alloc_str(body);
    let body_sid = body_word.as_str_id().unwrap_or(0);
    let text_fn = vm.alloc_native(NativeFn::RespText(body_sid))?;
    let json_fn = vm.alloc_native(NativeFn::RespJson(body_sid))?;
    let url_w = vm.alloc_str(clean);
    let resp = vm.alloc_obj(None)?;
    vm.set_obj_prop_name(resp, "ok", JsWord::TRUE)?;
    vm.set_obj_prop_name(resp, "status", JsWord::from_int(200))?;
    vm.set_obj_prop_name(resp, "url", url_w)?;
    vm.set_obj_prop_name(resp, "headers", headers_w)?;
    vm.set_obj_prop_name(resp, "text", text_fn)?;
    vm.set_obj_prop_name(resp, "json", json_fn)?;
    vm.make_resolved_promise(resp)
}

pub(super) fn doc_root_node_opts(d: &Document, id: usize, composed: bool) -> JsWord {
    let mut cur = id;
    for _ in 0..512 {
        if let Some(pid) = d.node(cur).and_then(|n| n.parent) {
            cur = pid;
        } else if composed && d.is_shadow_root(cur) {
            if let Some(host) = crate::html_dom::dom_shadow::shadow_host_of_node(d, cur) {
                cur = host;
            } else {
                break;
            }
        } else {
            break;
        }
    }
    if cur == d.root {
        JsWord::from_host(HostBuiltin::Document)
    } else {
        JsWord::from_elem_id(cur as u32)
    }
}

pub(super) enum CoercedChildArg {
    Elem(usize),
    Text(String),
}

pub(super) fn coerce_child_args(
    vm: &mut RegVm,
    args: &[JsWord],
    mut doc: Option<&mut Document>,
) -> Result<Vec<CoercedChildArg>, JsTrap> {
    let mut out = Vec::with_capacity(args.len());
    for &arg in args {
        if let Some(eid) = arg.as_elem_id() {
            out.push(CoercedChildArg::Elem(eid as usize));
        } else if !arg.is_nullish() {
            out.push(CoercedChildArg::Text(vm.to_string_word(arg, doc.as_deref_mut())?));
        }
    }
    Ok(out)
}

fn coerced_arg_to_node_id(d: &mut Document, arg: &CoercedChildArg) -> Option<usize> {
    match arg {
        CoercedChildArg::Elem(id) => Some(*id),
        CoercedChildArg::Text(s) => {
            if d.nodes.len() >= MAX_DOM_NODES {
                None
            } else {
                Some(d.create_text(s))
            }
        }
    }
}

pub(super) fn elem_append_prepend_coerced(
    d: &mut Document,
    eid: usize,
    args: &[CoercedChildArg],
    prepend: bool,
) {
    let ref_id = if prepend {
        d.node(eid).and_then(|n| n.children.first().copied())
    } else {
        None
    };
    for arg in args {
        let Some(cid) = coerced_arg_to_node_id(d, arg) else {
            continue;
        };
        if let Some(r) = ref_id {
            let _ = d.insert_before(eid, cid, Some(r));
        } else {
            let _ = d.append_child(eid, cid);
        }
    }
}

pub(super) fn elem_sibling_mutate_coerced(
    d: &mut Document,
    eid: usize,
    args: &[CoercedChildArg],
    op: &str,
) {
    let Some(pid) = d.node(eid).and_then(|n| n.parent) else {
        return;
    };
    let after_ref = d.node(pid).and_then(|p| {
        p.children
            .iter()
            .position(|&c| c == eid)
            .and_then(|i| p.children.get(i + 1).copied())
    });
    let ref_id = if op == "before" { Some(eid) } else { after_ref };
    for arg in args {
        let Some(cid) = coerced_arg_to_node_id(d, arg) else {
            continue;
        };
        let _ = d.insert_before(pid, cid, ref_id);
    }
    if op == "replaceWith" {
        let _ = d.remove_child(pid, eid);
    }
}
