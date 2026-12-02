use crate::constants::codec_util::format_iso_ms;
use crate::html_dom::Document;
use crate::nanbox::{HostBuiltin, JsWord};
use crate::reg_intrinsics::{call_method_builtin, new_builtin_ctor};
use crate::reg_json::json_parse;
use crate::reg_vm::{
    Microtask, NativeFn, PendingFramePush, RegVm,
    TimerEntry,
};
use crate::reg_vm_ops::SmallCallArgs;
use crate::zero_js_ast::JsTrap;
use std::borrow::Cow;
use super::parse_date_uri::*;

impl RegVm {
    pub(crate) fn call_word(
        &mut self,
        callee: JsWord,
        this_val: JsWord,
        args: &[JsWord],
        doc: Option<&mut Document>,
    ) -> Result<JsWord, JsTrap> {
        self.call_word_inner_impl(callee, this_val, args, doc, None)
    }

    pub(crate) fn call_word_or_defer(
        &mut self,
        callee: JsWord,
        this_val: JsWord,
        args: &[JsWord],
        doc: Option<&mut Document>,
        defer: &mut Option<PendingFramePush>,
    ) -> Result<JsWord, JsTrap> {
        self.call_word_inner_impl(callee, this_val, args, doc, Some(defer))
    }

    pub(super) fn call_word_inner_impl(
        &mut self,
        callee: JsWord,
        this_val: JsWord,
        args: &[JsWord],
        doc: Option<&mut Document>,
        defer: Option<&mut Option<PendingFramePush>>,
    ) -> Result<JsWord, JsTrap> {
        let mut cur_callee = callee;
        let mut cur_this = this_val;
        let mut bound_chunks: Vec<Vec<JsWord>> = Vec::new();
        for _ in 0..64 {
            let Some(nid) = cur_callee.as_nat_id() else { break; };
            let Some(NativeFn::BoundFn { func, this_val: bt, bound_args }) =
                self.native_fns.get(nid as usize)
            else {
                break;
            };
            bound_chunks.push(bound_args.clone());
            cur_this = *bt;
            cur_callee = *func;
        }
        let eff_args: Cow<'_, [JsWord]> = if bound_chunks.is_empty() {
            Cow::Borrowed(args)
        } else {
            let mut combined = Vec::new();
            for chunk in bound_chunks.iter().rev() {
                combined.extend_from_slice(chunk);
            }
            combined.extend_from_slice(args);
            Cow::Owned(combined)
        };
        if let Some(fid) = cur_callee.as_func_id() {
            let cl = self
                .closures
                .get(fid as usize)
                .cloned()
                .ok_or_else(|| JsTrap::TypeError("bad func".to_string()))?;
            if let Some(d) = defer {
                if self
                    .protos
                    .get(cl.proto_id as usize)
                    .is_some_and(|p| p.code.is_generator && !p.code.is_async)
                {
                    return self.alloc_generator_obj(
                        cl.proto_id,
                        cur_this,
                        eff_args.as_ref(),
                        &cl.upvals,
                    );
                }
                *d = Some(PendingFramePush {
                    proto_id: cl.proto_id,
                    this_val: cur_this,
                    args: SmallCallArgs::from_slice(eff_args.as_ref()),
                    upvals: cl.upvals,
                    new_call_inst: None,
                    gen_step: None,
                });
                return Ok(JsWord::UNDEFINED);
            }
            return self.exec_frame(cl.proto_id, cur_this, eff_args.as_ref(), &cl.upvals, doc);
        }
        if let Some(nid) = cur_callee.as_nat_id() {
            return self.call_native_word(nid, cur_this, eff_args.as_ref(), doc, defer);
        }
        self.call_host_or_obj_word(cur_callee, cur_this, eff_args.as_ref(), doc)
    }

    #[inline(never)]
    fn call_native_word(
        &mut self,
        nid: u32,
        this_val: JsWord,
        args: &[JsWord],
        mut doc: Option<&mut Document>,
        defer: Option<&mut Option<PendingFramePush>>,
    ) -> Result<JsWord, JsTrap> {
        let nf = self
            .native_fns
            .get(nid as usize)
            .cloned()
            .ok_or_else(|| JsTrap::TypeError("bad native fn".to_string()))?;
        match nf {
                NativeFn::PromiseResolve(pid) => {
                    let v = args.first().copied().unwrap_or(JsWord::UNDEFINED);
                    self.settle_promise(pid, false, v)?;
                    Ok(JsWord::UNDEFINED)
                }
                NativeFn::PromiseReject(pid) => {
                    let v = args.first().copied().unwrap_or(JsWord::UNDEFINED);
                    self.settle_promise(pid, true, v)?;
                    Ok(JsWord::UNDEFINED)
                }
                NativeFn::ResumeAsync { frame_id, is_reject } => {
                    let v = args.first().copied().unwrap_or(JsWord::UNDEFINED);
                    self.resume_suspended_frame(frame_id, is_reject, v, doc)?;
                    Ok(JsWord::UNDEFINED)
                }
                NativeFn::AbortRemoveListener { target, event, handler, capture } => {
                    let ev_w = self.alloc_str(event);
                    call_method_builtin(
                        self,
                        target,
                        "removeEventListener",
                        &[ev_w, handler, JsWord::from_bool(capture)],
                        doc,
                    )
                }
                NativeFn::RespText(sid) => self.make_resolved_promise(JsWord::from_str_id(sid)),
                NativeFn::RespJson(sid) => {
                    let body = self.strings.get(sid as usize).cloned().unwrap_or_default();
                    let parsed = json_parse(self, &body)?;
                    self.make_resolved_promise(parsed)
                }
                NativeFn::DateCtor => Ok(self.alloc_str(format_iso_ms(epoch_ms()))),
                NativeFn::ErrorCtor(kind) => self.alloc_error_obj(kind, args),
                NativeFn::ImageCtor => self.alloc_image_obj(),
                NativeFn::RegExpCtor => {
                    let pat = args
                        .first()
                        .copied()
                        .filter(|&w| w != JsWord::UNDEFINED)
                        .map(|w| self.format_word(w))
                        .unwrap_or_default();
                    let flg = args
                        .get(1)
                        .copied()
                        .filter(|&w| w != JsWord::UNDEFINED)
                        .map(|w| self.format_word(w))
                        .unwrap_or_default();
                    self.alloc_regexp(&pat, &flg)
                }
                NativeFn::StringCtor => {
                    let s = self.eval_string_ctor_arg(args, true, doc)?;
                    Ok(self.alloc_str(s))
                }
                NativeFn::NumberCtor => {
                    let n = match args.first().copied() {
                        Some(w) => {
                            let pw = self.try_symbol_to_primitive(w, "number", doc.as_deref_mut())?.unwrap_or(w);
                            if let Some(bid) = pw.as_bigint_id() {
                                self.bigint_val(bid) as f64
                            } else {
                                self.to_num(pw)
                            }
                        }
                        None => 0.0,
                    };
                    Ok(JsWord::from_num(n))
                }
                NativeFn::BooleanCtor => {
                    let b = args.first().is_some_and(|&w| self.is_truthy(w));
                    Ok(JsWord::from_bool(b))
                }
                NativeFn::BigIntCtor => self.eval_bigint_ctor(args.first().copied().unwrap_or(JsWord::UNDEFINED)),
                NativeFn::IterNext => self.eval_iter_next(this_val),
                NativeFn::ReturnThis => Ok(this_val),
                NativeFn::SymbolCtor => {
                    let desc = args.first().copied().filter(|&w| w != JsWord::UNDEFINED).map(|w| self.format_word(w));
                    self.alloc_symbol(desc)
                }
                NativeFn::FunctionCtor => return Err(JsTrap::DynamicCodeForbidden),
                NativeFn::SymbolFor => {
                    let key = args.first().map(|&w| self.format_word(w)).unwrap_or_default();
                    self.symbol_for(key)
                }
                NativeFn::SymbolKeyFor => {
                    let sym_w = args.first().copied().unwrap_or(JsWord::UNDEFINED);
                    self.symbol_key_for(sym_w)
                }
                NativeFn::IsNaN => {
                    let is_n = args.first().is_none_or(|&w| self.to_num(w).is_nan());
                    Ok(JsWord::from_bool(is_n))
                }
                NativeFn::IsFinite => {
                    let is_f = args.first().is_some_and(|&w| self.to_num(w).is_finite());
                    Ok(JsWord::from_bool(is_f))
                }
                NativeFn::ParseInt => {
                    let s = args.first().map(|&w| self.format_word(w)).unwrap_or_default();
                    let rad = args.get(1).copied().filter(|&w| w != JsWord::UNDEFINED).map(|w| self.to_num(w));
                    Ok(JsWord::from_num(js_parse_int(&s, rad)))
                }
                NativeFn::ParseFloat => {
                    let s = args.first().map(|&w| self.format_word(w)).unwrap_or_default();
                    Ok(JsWord::from_num(js_parse_float(&s)))
                }
                NativeFn::EncodeUri => {
                    let s = args.first().map(|&w| self.format_word(w)).unwrap_or_default();
                    Ok(self.alloc_str(js_encode_uri(&s)))
                }
                NativeFn::DecodeUri => {
                    let s = args.first().map(|&w| self.format_word(w)).unwrap_or_default();
                    let dec = js_decode_uri(&s)?;
                    Ok(self.alloc_str(dec))
                }
                NativeFn::EncodeUriComponent => {
                    let s = args.first().map(|&w| self.format_word(w)).unwrap_or_default();
                    Ok(self.alloc_str(js_encode_uri_component(&s)))
                }
                NativeFn::DecodeUriComponent => {
                    let s = args.first().map(|&w| self.format_word(w)).unwrap_or_default();
                    let dec = js_decode_uri_component(&s)?;
                    Ok(self.alloc_str(dec))
                }
                NativeFn::Escape => {
                    let s = match args.first().copied() {
                        Some(w) => self.to_string_word(w, doc)?,
                        None => "undefined".to_string(),
                    };
                    Ok(self.alloc_str(js_escape(&s)))
                }
                NativeFn::Unescape => {
                    let s = match args.first().copied() {
                        Some(w) => self.to_string_word(w, doc)?,
                        None => "undefined".to_string(),
                    };
                    Ok(self.alloc_str(js_unescape(&s)))
                }
                NativeFn::ProxyCtor => {
                    Err(JsTrap::TypeError("Constructor Proxy requires 'new'".to_string()))
                }
                NativeFn::ProxyRevoke(oid) => {
                    if self.proxy_targets.contains_key(&oid) {
                        self.proxy_targets.insert(oid, (JsWord::UNDEFINED, JsWord::UNDEFINED));
                    }
                    Ok(JsWord::UNDEFINED)
                }
                NativeFn::ReflectObj => {
                    Err(JsTrap::TypeError("Reflect is not a function".to_string()))
                }
                NativeFn::ReflectMethod(m) => self.exec_reflect_method(m, args, doc),
                NativeFn::Noop => {
                    if let Some(seq_w) = args.first().copied() {
                        if let Some(seq) = seq_w.as_int().filter(|&n| n >= 0) {
                            let sid = seq as u64;
                            self.timers.retain(|t| t.seq != sid);
                            self.timer_args.remove(&sid);
                        }
                    }
                    Ok(JsWord::UNDEFINED)
                }
                NativeFn::ConstReturn(w) => Ok(w),
                NativeFn::ProtoTearOff { kind, method } => {
                    self.exec_proto_tearoff(kind, method, this_val, args, doc)
                }
                NativeFn::RegExpTest(oid) => self.exec_regexp(oid, args, false),
                NativeFn::RegExpExec(oid) => self.exec_regexp(oid, args, true),
                NativeFn::PromCombStep { comb_id, idx, is_reject } => {
                    let v = args.first().copied().unwrap_or(JsWord::UNDEFINED);
                    self.exec_prom_comb_step(comb_id, idx, is_reject, v)
                }
                NativeFn::BoundFn { func, this_val: bound_this, bound_args } => {
                    let mut combined = bound_args;
                    combined.extend_from_slice(args);
                    self.call_word(func, bound_this, &combined, doc)
                }
                NativeFn::GenStep(k) => {
                    let arg = args.first().copied().unwrap_or(JsWord::UNDEFINED);
                    self.run_generator_step(this_val, k, arg, doc, defer)
                }
        }
    }

    #[inline(never)]
    fn call_host_or_obj_word(
        &mut self,
        callee: JsWord,
        this_val: JsWord,
        args: &[JsWord],
        doc: Option<&mut Document>,
    ) -> Result<JsWord, JsTrap> {
        if let Some(host) = callee.as_host() {
            return match host {
                HostBuiltin::BlindFetch => crate::reg_intrinsics_std::eval_reg_fetch(self, args),
                HostBuiltin::Fetch => crate::reg_intrinsics_std::eval_reg_fetch_async(self, args, doc),
                HostBuiltin::SetTimeout => {
                    let cb = args.first().copied().unwrap_or(JsWord::UNDEFINED);
                    if cb.as_str_id().is_some() {
                        return Err(JsTrap::DynamicCodeForbidden);
                    }
                    let delay_ms = args.get(1).map_or(0u64, |&w| self.to_num(w).max(0.0) as u64);
                    let seq = self.next_timer_seq.saturating_add(1);
                    self.next_timer_seq = seq;
                    if args.len() > 2 {
                        self.timer_args.insert(seq, args[2..].to_vec());
                    }
                    self.timers.push(TimerEntry { delay_ms, seq, cb });
                    Ok(JsWord::from_int(seq as i32))
                }
                HostBuiltin::QueueMicrotask => {
                    let cb = args.first().copied().unwrap_or(JsWord::UNDEFINED);
                    self.microtasks.push_back(Microtask {
                        cb: Some(cb),
                        arg: JsWord::UNDEFINED,
                        is_reject: false,
                        target_prom: None,
                    });
                    Ok(JsWord::UNDEFINED)
                }
                HostBuiltin::Object => {
                    let first = args.first().copied().unwrap_or(JsWord::UNDEFINED);
                    if !first.is_nullish() && Self::is_non_prim(first) {
                        Ok(first)
                    } else {
                        self.alloc_obj(None)
                    }
                }
                HostBuiltin::Array => new_builtin_ctor(self, HostBuiltin::Array, args, doc),
                _ => Err(JsTrap::TypeError(format!("not callable: {}", self.format_word(callee)))),
            };
        }
        if let Some(oid) = callee.as_obj_id() {
            if !self.proxy_targets.is_empty() && self.proxy_targets.contains_key(&oid) {
                return self.proxy_apply_depth(oid, this_val, args, doc, 0);
            }
            if let Some(f) = self.get_obj_prop_by_name(oid, "__call__") {
                if f.as_func_id().is_some() || f.as_nat_id().is_some() || f.as_host().is_some() {
                    return self.call_word(f, this_val, args, doc);
                }
            }
            return call_method_builtin(self, callee, "__call__", args, doc);
        }
        Err(JsTrap::TypeError(format!("not callable: {}", self.format_word(callee))))
    }

    pub(super) fn read_array_like_args(&self, w: JsWord) -> Result<Vec<JsWord>, JsTrap> {
        if let Some(aid) = w.as_arr_id() {
            return Ok(self.arrays.get(aid as usize).cloned().unwrap_or_default());
        }
        if let Some(oid) = w.as_obj_id() {
            let len = self
                .get_obj_prop_by_name(oid, "length")
                .map_or(0, |lw| (self.to_num(lw).max(0.0) as usize).min(4096));
            let mut out = Vec::with_capacity(len);
            for i in 0..len {
                out.push(
                    self.get_obj_prop_by_name(oid, &i.to_string())
                        .unwrap_or(JsWord::UNDEFINED),
                );
            }
            return Ok(out);
        }
        Err(JsTrap::TypeError("CreateListFromArrayLike called on non-object".to_string()))
    }

    fn proxy_call_or_construct(
        &mut self,
        oid: u32,
        this_or_nt: JsWord,
        args: &[JsWord],
        is_construct: bool,
        mut doc: Option<&mut Document>,
        depth: usize,
    ) -> Result<JsWord, JsTrap> {
        use crate::reg_vm_ic::ProxyTrapLookup;
        let trap_name = if is_construct { "construct" } else { "apply" };
        match self.resolve_proxy_trap(oid, trap_name, None, doc.as_deref_mut(), depth)? {
            ProxyTrapLookup::NotProxy => Err(JsTrap::TypeError(
                if is_construct { "not a constructor" } else { "not callable" }.to_string(),
            )),
            ProxyTrapLookup::Trap { target, handler, trap } => {
                let args_arr = self.alloc_arr(args.to_vec())?;
                let trap_args = if is_construct {
                    [target, args_arr, this_or_nt]
                } else {
                    [target, this_or_nt, args_arr]
                };
                let res = self.call_word(trap, handler, &trap_args, doc)?;
                if is_construct && !Self::is_non_prim(res) {
                    return Err(JsTrap::TypeError("Proxy 'construct' trap must return an object".to_string()));
                }
                Ok(res)
            }
            ProxyTrapLookup::Forward(target) => {
                if let Some(t_oid) = target.as_obj_id() {
                    if self.proxy_targets.contains_key(&t_oid) {
                        return self.proxy_call_or_construct(
                            t_oid, this_or_nt, args, is_construct, doc, depth.saturating_add(1),
                        );
                    }
                }
                if is_construct {
                    self.new_call(target, args, doc)
                } else {
                    self.call_word(target, this_or_nt, args, doc)
                }
            }
        }
    }

    fn proxy_apply_depth(
        &mut self,
        oid: u32,
        this_val: JsWord,
        args: &[JsWord],
        doc: Option<&mut Document>,
        depth: usize,
    ) -> Result<JsWord, JsTrap> {
        self.proxy_call_or_construct(oid, this_val, args, false, doc, depth)
    }

    pub(super) fn proxy_construct_depth(
        &mut self,
        oid: u32,
        args: &[JsWord],
        new_target: JsWord,
        doc: Option<&mut Document>,
        depth: usize,
    ) -> Result<JsWord, JsTrap> {
        self.proxy_call_or_construct(oid, new_target, args, true, doc, depth)
    }
}
