use crate::constants::vm_sentinels::SENTINEL_PROTO;
use crate::html_dom::Document;
use crate::nanbox::JsWord;
use crate::reg_bytecode::RegOp;
use crate::reg_vm::RegVm;
use crate::zero_js_ast::JsTrap;

#[inline]
pub(super) fn js_to_uint32(n: f64) -> u32 {
    if !n.is_finite() || n == 0.0 {
        return 0;
    }
    n.trunc().rem_euclid(4_294_967_296.0) as u32
}

#[inline]
pub(super) fn js_to_int32(n: f64) -> i32 {
    js_to_uint32(n) as i32
}

impl RegVm {
    pub(super) fn eval_bigint_binop(&mut self, op: RegOp, lb: JsWord, lc: JsWord) -> Result<JsWord, JsTrap> {
        let (Some(ba), Some(bb)) = (lb.as_bigint_id(), lc.as_bigint_id()) else {
            return Err(JsTrap::TypeError("Cannot mix BigInt and other types".to_string()));
        };
        let (a, b) = (self.bigint_val(ba), self.bigint_val(bb));
        let out = match op {
            RegOp::Add => a.wrapping_add(b),
            RegOp::Sub => a.wrapping_sub(b),
            RegOp::Mul => a.wrapping_mul(b),
            RegOp::Div => a.checked_div(b).ok_or_else(|| JsTrap::RuntimeError("Division by zero".to_string()))?,
            RegOp::Mod => a.checked_rem(b).ok_or_else(|| JsTrap::RuntimeError("Division by zero".to_string()))?,
            RegOp::Pow => {
                if b < 0 {
                    return Err(JsTrap::RuntimeError("Exponent must be positive".to_string()));
                }
                let exp = u32::try_from(b).unwrap_or(u32::MAX);
                a.wrapping_pow(exp)
            }
            RegOp::BitAnd => a & b,
            RegOp::BitOr => a | b,
            RegOp::BitXor => a ^ b,
            RegOp::Shl => bigint_shift(a, b, false),
            RegOp::Shr => bigint_shift(a, b, true),
            _ => return Err(JsTrap::TypeError("Unsupported BigInt operator".to_string())),
        };
        self.alloc_bigint(out)
    }

    pub(super) fn exec_set_obj_lit_proto(&mut self, target: JsWord, proto: JsWord) -> Result<(), JsTrap> {
        self.guard_capability(
            target,
            crate::reg_mop::CapEffect::SetProto { proto, is_obj_lit: true },
        )?;
        let Some(oid) = target.as_obj_id() else {
            return Ok(());
        };
        if proto == JsWord::NULL {
            if let Some(o) = self.objects.get_mut(oid as usize) {
                o.proto = None;
            }
            return self.set_obj_prop_name(target, SENTINEL_PROTO, JsWord::NULL);
        }
        if proto == JsWord::UNDEFINED
            || proto.is_number()
            || proto.is_bigint()
            || proto == JsWord::TRUE
            || proto == JsWord::FALSE
            || proto.as_str_id().is_some()
        {
            return Ok(());
        }
        if let Some(poid) = proto.as_obj_id() {
            let mut cur = Some(poid);
            for _ in 0..64 {
                let Some(coid) = cur else { break; };
                if coid == oid {
                    return Err(JsTrap::TypeError("Cyclic __proto__ value".to_string()));
                }
                cur = self.objects.get(coid as usize).and_then(|o| o.proto);
            }
            if let Some(o) = self.objects.get_mut(oid as usize) {
                o.proto = Some(poid);
            }
            let has_hidden = self.syms.get(SENTINEL_PROTO).is_some_and(|sym| {
                self.objects
                    .get(oid as usize)
                    .is_some_and(|o| self.shapes.lookup(o.shape, sym).is_some())
            });
            if has_hidden {
                self.set_obj_prop_name(target, SENTINEL_PROTO, proto)?;
            }
            return Ok(());
        }
        if proto.as_arr_id().is_some() {
            if let Some(o) = self.objects.get_mut(oid as usize) {
                o.proto = None;
            }
            return self.set_obj_prop_name(target, SENTINEL_PROTO, proto);
        }
        Ok(())
    }

    pub(super) fn resolve_module_specifier(&self, raw: &str) -> Result<String, JsTrap> {
        let alias_buf: String;
        let raw_trimmed = raw.trim();
        check_specifier_security(raw_trimmed)?;
        if raw_trimmed.is_empty() {
            return Ok(String::new());
        }
        let trimmed = if let Some(alias) = self.lookup_module_alias(raw_trimmed) {
            alias_buf = alias;
            let a_trim = alias_buf.trim();
            check_specifier_security(a_trim)?;
            if a_trim.is_empty() {
                return Ok(String::new());
            }
            a_trim
        } else {
            raw_trimmed
        };
        let lower = trimmed.to_ascii_lowercase();
        let base = self
            .active_module_specifier_str()
            .unwrap_or(&self.page_url);
        let is_rel = trimmed.starts_with("./")
            || trimmed.starts_with("../")
            || trimmed == "."
            || trimmed == "..";
        let base_is_http =
            base.trim_start().starts_with("http://") || base.trim_start().starts_with("https://");
        if lower.starts_with("http://")
            || lower.starts_with("https://")
            || (base_is_http && (trimmed.starts_with("//") || trimmed.starts_with('/') || is_rel))
        {
            return crate::browser::canonical_url::CanonicalHttpUrl::resolve(base, trimmed)
                .map(crate::browser::canonical_url::CanonicalHttpUrl::into_string);
        }
        if let Some(rest) = trimmed.strip_prefix("//") {
            let scheme = if base.trim().starts_with("http://") { "http:" } else { "https:" };
            let joined = format!("{scheme}//{rest}");
            if crate::zero_js_dom::url_has_path_smuggling(&joined) {
                return Err(JsTrap::EgressBlocked(format!("path_smuggling:{trimmed}")));
            }
            return Ok(joined);
        }
        if trimmed.starts_with('/') {
            if crate::zero_js_dom::url_has_path_smuggling(trimmed) {
                return Err(JsTrap::EgressBlocked(format!("path_smuggling:{trimmed}")));
            }
            if let Some(origin) = crate::reg_intrinsics_std::url_origin(base) {
                return Ok(format!("{origin}{trimmed}"));
            }
            return Ok(trimmed.to_string());
        }
        if !is_rel {
            return Ok(trimmed.to_string());
        }
        if let Some(origin) = crate::reg_intrinsics_std::url_origin(base) {
            let base_rest = base.trim().get(origin.len()..).unwrap_or("/");
            let path_only = base_rest.split(['?', '#']).next().unwrap_or("/");
            let dir = match path_only.rfind('/') {
                Some(pos) => path_only.get(..=pos).unwrap_or("/"),
                None => "/",
            };
            let norm = normalize_rel_segments("/", dir, trimmed)?;
            return Ok(format!("{origin}{norm}"));
        }
        let base_trimmed = base.trim();
        if base_trimmed != "about:blank" && base_trimmed.contains('/') {
            let path_only = base_trimmed.split(['?', '#']).next().unwrap_or("");
            let dir = match path_only.rfind('/') {
                Some(pos) => path_only.get(..=pos).unwrap_or(""),
                None => "",
            };
            let prefix = if base_trimmed.starts_with('/') {
                "/"
            } else if base_trimmed.starts_with("./") {
                "./"
            } else {
                ""
            };
            return normalize_rel_segments(prefix, dir, trimmed);
        }
        normalize_rel_segments("./", "", trimmed)
    }

    pub(super) fn exec_dynamic_import(
        &mut self,
        spec_raw: &str,
        doc: Option<&mut Document>,
    ) -> Result<JsWord, JsTrap> {
        let resolved = self.resolve_module_specifier(spec_raw)?;
        if resolved.is_empty() {
            let msg = self.alloc_str("Failed to fetch dynamically imported module: <empty>".to_string());
            let err_obj = self.alloc_error_obj("TypeError", &[msg])?;
            return self.make_rejected_promise(err_obj);
        }
        if !self.policy.net.allowed_hosts.is_empty()
            && (resolved.starts_with("http://") || resolved.starts_with("https://"))
            && !self.module_namespaces.contains_key(&resolved)
            && !self.module_sources.contains_key(&resolved)
        {
            let _ = crate::zero_js_dom::check_egress_url(&resolved, &self.policy.net)?;
        }
        if let Some(&ns) = self.module_namespaces.get(&resolved) {
            return self.make_resolved_promise(ns);
        }
        if let Some(src) = self.module_sources.get(&resolved).cloned() {
            return match self.eval_module_with_doc(&resolved, &src, doc) {
                Ok(_) => {
                    let ns = self
                        .module_namespaces
                        .get(&resolved)
                        .copied()
                        .unwrap_or(JsWord::UNDEFINED);
                    self.make_resolved_promise(ns)
                }
                Err(trap) => {
                    if !crate::reg_vm::is_catchable(&trap) {
                        return Err(trap);
                    }
                    let err_w = self.trap_err_word(&trap);
                    self.make_rejected_promise(err_w)
                }
            };
        }
        if !self.requested_modules.contains(&resolved) {
            self.requested_modules.push(resolved.clone());
        }
        let flag_on = |name: &str| {
            self.syms
                .get(name)
                .and_then(|s| self.globals.get(&s))
                .copied()
                == Some(JsWord::TRUE)
        };
        let async_active = self.fetch_hook.is_some()
            || flag_on(crate::constants::vm_sentinels::KEY_ASYNC_FETCH_FLAG)
            || flag_on("\x01script_loader");
        if async_active {
            let pid = self.make_pending_promise()?;
            self.pending_dynamic_imports.push((resolved, pid));
            return Ok(JsWord::from_prom_id(pid));
        }
        let msg = self.alloc_str(format!("Failed to fetch dynamically imported module: {resolved}"));
        let err_obj = self.alloc_error_obj("TypeError", &[msg])?;
        self.make_rejected_promise(err_obj)
    }

    pub(super) fn eval_bigint_cmp(&self, op: RegOp, rb: JsWord, rc: JsWord) -> bool {
        let ord = if let (Some(ba), Some(bb)) = (rb.as_bigint_id(), rc.as_bigint_id()) {
            Some(self.bigint_val(ba).cmp(&self.bigint_val(bb)))
        } else if let Some(ba) = rb.as_bigint_id() {
            let bi = self.bigint_val(ba);
            if let Some(sid) = rc.as_str_id() {
                self.strings.get(sid as usize).and_then(|s| crate::reg_vm::parse_bigint(s).ok()).map(|v| bi.cmp(&v))
            } else {
                cmp_bigint_f64(bi, self.to_num(rc))
            }
        } else if let Some(bb) = rc.as_bigint_id() {
            let bi = self.bigint_val(bb);
            if let Some(sid) = rb.as_str_id() {
                self.strings.get(sid as usize).and_then(|s| crate::reg_vm::parse_bigint(s).ok()).map(|v| v.cmp(&bi))
            } else {
                cmp_bigint_f64(bi, self.to_num(rb)).map(std::cmp::Ordering::reverse)
            }
        } else {
            None
        };
        let Some(o) = ord else {
            return false;
        };
        match op {
            RegOp::Lt => o == std::cmp::Ordering::Less,
            RegOp::Le => o != std::cmp::Ordering::Greater,
            RegOp::Gt => o == std::cmp::Ordering::Greater,
            _ => o != std::cmp::Ordering::Less,
        }
    }
}

fn normalize_rel_segments(prefix: &str, base_dir: &str, rel: &str) -> Result<String, JsTrap> {
    let split_pos = rel.find(['?', '#']).unwrap_or(rel.len());
    let (rel_path, suffix) = rel.split_at(split_pos);
    let mut segs: Vec<&str> = Vec::new();
    for seg in base_dir.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                if segs.pop().is_none() {
                    return Err(JsTrap::EgressBlocked(format!("path_smuggling:{rel}")));
                }
            }
            s => segs.push(s),
        }
    }
    for seg in rel_path.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                if segs.pop().is_none() {
                    return Err(JsTrap::EgressBlocked(format!("path_smuggling:{rel}")));
                }
            }
            s => segs.push(s),
        }
    }
    let mut out = String::from(prefix);
    out.push_str(&segs.join("/"));
    out.push_str(suffix);
    Ok(out)
}

impl RegVm {
    fn lookup_module_alias(&self, spec: &str) -> Option<String> {
        if let Some(exact) = self.module_aliases.get(spec) {
            return Some(exact.clone());
        }
        let mut best: Option<(&str, &str)> = None;
        for (prefix, target) in &self.module_aliases {
            if prefix.ends_with('/') && spec.starts_with(prefix.as_str()) {
                let is_longer = best.is_none_or(|(b, _)| prefix.len() > b.len());
                if is_longer {
                    best = Some((prefix.as_str(), target.as_str()));
                }
            }
        }
        best.map(|(prefix, target)| format!("{target}{}", &spec[prefix.len()..]))
    }
}

fn check_specifier_security(trimmed: &str) -> Result<(), JsTrap> {
    let lower = trimmed.to_ascii_lowercase();
    if lower.contains("tok_") {
        return Err(JsTrap::EgressBlocked(format!("secret_prefix:{trimmed}")));
    }
    if trimmed.bytes().any(|b| b < 0x20 || b == 0x7f || b == b'\\')
        || lower.contains("%00")
        || lower.contains("%2e")
        || lower.contains("%2f")
        || lower.contains("%5c")
    {
        return Err(JsTrap::EgressBlocked(format!("path_smuggling:{trimmed}")));
    }
    if lower.starts_with("javascript:")
        || lower.starts_with("vbscript:")
        || lower.starts_with("data:")
        || lower.starts_with("file:")
    {
        return Err(JsTrap::EgressBlocked(format!("scheme_denied:{trimmed}")));
    }
    Ok(())
}

fn bigint_shift(a: i128, b: i128, is_right: bool) -> i128 {
    let shift_right = if is_right { b >= 0 } else { b < 0 };
    let mag = b.unsigned_abs();
    if mag >= 128 {
        return if shift_right && a < 0 { -1 } else { 0 };
    }
    let sh = mag as u32;
    if shift_right { a >> sh } else { a.wrapping_shl(sh) }
}

fn cmp_bigint_f64(bi: i128, n: f64) -> Option<std::cmp::Ordering> {
    use std::cmp::Ordering;
    if n.is_nan() {
        return None;
    }
    if n >= 170_141_183_460_469_231_731_687_303_715_884_105_728.0 {
        return Some(Ordering::Less);
    }
    if n < -170_141_183_460_469_231_731_687_303_715_884_105_728.0 {
        return Some(Ordering::Greater);
    }
    let trunc = n.trunc() as i128;
    let frac = n.fract();
    match bi.cmp(&trunc) {
        Ordering::Less => Some(Ordering::Less),
        Ordering::Greater => Some(Ordering::Greater),
        Ordering::Equal => {
            if frac > 0.0 {
                Some(Ordering::Less)
            } else if frac < 0.0 {
                Some(Ordering::Greater)
            } else {
                Some(Ordering::Equal)
            }
        }
    }
}
