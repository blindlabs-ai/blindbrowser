//! WebIDL/MOP arity, function-name, prototype-ownership, and internal own-slot helpers.

use crate::nanbox::{HostBuiltin, JsWord};
use crate::reg_vm::{NativeFn, RegVm};
use crate::zero_js_ast::JsTrap;

const WINDOW_OWN_HOST_PROPS: &[&str] = &[
    "closed",
    "crypto",
    "devicePixelRatio",
    "document",
    "frames",
    "history",
    "innerHeight",
    "innerWidth",
    "length",
    "location",
    "name",
    "navigator",
    "origin",
    "outerHeight",
    "outerWidth",
    "pageXOffset",
    "pageYOffset",
    "parent",
    "screen",
    "screenLeft",
    "screenTop",
    "screenX",
    "screenY",
    "scrollX",
    "scrollY",
    "self",
    "top",
    "trustedTypes",
    "visualViewport",
    "window",
];

pub(crate) fn is_window_own_host_prop(prop: &str) -> bool {
    WINDOW_OWN_HOST_PROPS.binary_search(&prop).is_ok()
}

pub(crate) fn is_window_unforgeable_accessor(prop: &str) -> bool {
    prop == "window"
}

impl RegVm {
    /// Writes an internal WebIDL/host own data slot directly on `ObjId`, bypassing any
    /// prototype getter-only accessor that would otherwise silently drop the write.
    pub(crate) fn set_own_slot_name(
        &mut self,
        obj: JsWord,
        name: &str,
        val: JsWord,
    ) -> Result<(), JsTrap> {
        if let Some(oid) = obj.as_obj_id() {
            let sym = self.syms.intern(name);
            self.set_obj_slot_sym(oid, sym, val)
        } else {
            self.set_obj_prop_name(obj, name, val)
        }
    }

    pub(crate) fn fn_arity_length(&self, obj: JsWord) -> Option<usize> {
        let mut cur = obj;
        let mut sub = 0usize;
        for _ in 0..8 {
            if let Some(fid) = cur.as_func_id() {
                let cl = self.closures.get(fid as usize)?;
                let len = self
                    .protos
                    .get(cl.proto_id as usize)
                    .map_or(0, |p| usize::from(p.code.param_count));
                return Some(len.saturating_sub(sub));
            }
            if let Some(cid) = cur.as_class_id() {
                if crate::reg_intrinsics::reg_webapi::is_singleton_class(self, cid) {
                    return None;
                }
                let cls = self.classes.get(cid as usize)?;
                let len = cls
                    .ctor_proto
                    .and_then(|pid| self.protos.get(pid as usize))
                    .map_or(0, |p| usize::from(p.code.param_count));
                return Some(len.saturating_sub(sub));
            }
            if let Some(nid) = cur.as_nat_id() {
                let nat = self.native_fns.get(nid as usize)?;
                if let NativeFn::BoundFn { func, bound_args, .. } = nat {
                    sub = sub.saturating_add(bound_args.len());
                    cur = *func;
                    continue;
                }
                let len: usize = match nat {
                    NativeFn::DateCtor => 7,
                    NativeFn::IteratorCtor => 0,
                    NativeFn::RegExpCtor | NativeFn::ParseInt | NativeFn::ProxyCtor => 2,
                    NativeFn::FunctionCtor
                    | NativeFn::ErrorCtor(_)
                    | NativeFn::StringCtor
                    | NativeFn::NumberCtor
                    | NativeFn::BooleanCtor
                    | NativeFn::BigIntCtor
                    | NativeFn::SymbolCtor
                    | NativeFn::SymbolFor
                    | NativeFn::SymbolKeyFor
                    | NativeFn::IsNaN
                    | NativeFn::IsFinite
                    | NativeFn::ParseFloat
                    | NativeFn::EncodeUriComponent
                    | NativeFn::DecodeUriComponent
                    | NativeFn::EncodeUri
                    | NativeFn::DecodeUri
                    | NativeFn::Escape
                    | NativeFn::Unescape
                    | NativeFn::StructuredClone
                    | NativeFn::PromiseResolve(_)
                    | NativeFn::PromiseReject(_)
                    | NativeFn::RegExpTest(_)
                    | NativeFn::RegExpExec(_)
                    | NativeFn::PromCombStep { .. } => 1,
                    NativeFn::ReflectObj => return None,
                    NativeFn::ProtoTearOff { kind, method } => {
                        if let crate::reg_vm::BuiltInProtoKind::WebClass(cid) = kind {
                            if let Some(iface) =
                                crate::reg_intrinsics::reg_webapi::class_webidl_iface(self, *cid)
                            {
                                let norm = if iface == "HTMLDocument" { "Document" } else { iface };
                                if let Some(sig) =
                                    crate::webapi::webidl_table::webidl_op_sig(norm, method)
                                {
                                    return Some(usize::from(sig.min_arity).saturating_sub(sub));
                                }
                            }
                        }
                        if *kind == crate::reg_vm::BuiltInProtoKind::Iterator {
                            return Some(
                                usize::from(*method != "toArray").saturating_sub(sub),
                            );
                        }
                        match *method {
                            "hasOwnProperty" | "isPrototypeOf" | "propertyIsEnumerable" => 1,
                            _ => 0,
                        }
                    }
                    _ => 0,
                };
                return Some(len.saturating_sub(sub));
            }
            if let Some(h) = cur.as_host() {
                let len: usize = match h {
                    HostBuiltin::Object
                    | HostBuiltin::Array
                    | HostBuiltin::Promise
                    | HostBuiltin::Fetch
                    | HostBuiltin::BlindFetch
                    | HostBuiltin::SetTimeout
                    | HostBuiltin::QueueMicrotask => 1,
                    HostBuiltin::Uint8ArrayCtor => 3,
                    HostBuiltin::MapCtor | HostBuiltin::SetCtor => 0,
                    _ => return None,
                };
                return Some(len.saturating_sub(sub));
            }
            return None;
        }
        None
    }

    fn accessor_closure_fn_name(&self, fid: u32) -> Option<String> {
        use crate::webapi::webapi_dom_proto::{DOM_GET_PREFIX, DOM_SET_PREFIX};
        use crate::webapi::webidl_nonnode_proto::{WEBIDL_GET_PREFIX, WEBIDL_SET_PREFIX};
        let pid = self.closures.get(fid as usize)?.proto_id;
        let sym = self.protos.get(pid as usize)?.code.call_sites.first()?.sym;
        let raw = self.syms.resolve(sym);
        if let Some(rest) = raw.strip_prefix(WEBIDL_GET_PREFIX) {
            return rest.split_once(':').map(|(_, prop)| format!("get {prop}"));
        }
        if let Some(rest) = raw.strip_prefix(WEBIDL_SET_PREFIX) {
            return rest.split_once(':').map(|(_, prop)| format!("set {prop}"));
        }
        if let Some(prop) = raw.strip_prefix(DOM_GET_PREFIX) {
            return Some(format!("get {prop}"));
        }
        raw.strip_prefix(DOM_SET_PREFIX).map(|prop| format!("set {prop}"))
    }

    pub(crate) fn fn_name_str(&self, obj: JsWord) -> Option<String> {
        if let Some(fid) = obj.as_func_id() {
            return self.accessor_closure_fn_name(fid);
        }
        if let Some(cid) = obj.as_class_id() {
            if crate::reg_intrinsics::reg_webapi::is_singleton_class(self, cid) {
                return None;
            }
            let raw = self.classes.get(cid as usize).map(|c| self.syms.resolve(c.name))?;
            return Some(raw.strip_prefix('\x01').unwrap_or(raw).to_string());
        }
        if let Some(nid) = obj.as_nat_id() {
            let nat = self.native_fns.get(nid as usize)?;
            return match nat {
                NativeFn::ErrorCtor(k) => Some((*k).to_string()),
                NativeFn::ProtoTearOff { method, .. } => {
                    if let Some(st) = method.strip_prefix("__static_") {
                        return Some(st.to_string());
                    }
                    if let Some(gt) = method.strip_prefix("__get_") {
                        return Some(format!("get {gt}"));
                    }
                    let s = method
                        .strip_prefix("Symbol(")
                        .and_then(|rest| rest.strip_suffix(')'))
                        .map_or_else(|| (*method).to_string(), |sym| format!("[{sym}]"));
                    Some(s)
                }
                NativeFn::BoundFn { func, .. } => {
                    self.fn_name_str(*func).map(|n| format!("bound {n}"))
                }
                NativeFn::DateCtor => Some("Date".to_string()),
                NativeFn::RegExpCtor => Some("RegExp".to_string()),
                NativeFn::FunctionCtor => Some("Function".to_string()),
                NativeFn::StringCtor => Some("String".to_string()),
                NativeFn::NumberCtor => Some("Number".to_string()),
                NativeFn::BooleanCtor => Some("Boolean".to_string()),
                NativeFn::BigIntCtor => Some("BigInt".to_string()),
                NativeFn::IteratorCtor => Some("Iterator".to_string()),
                NativeFn::SymbolCtor => Some("Symbol".to_string()),
                NativeFn::SymbolFor => Some("for".to_string()),
                NativeFn::SymbolKeyFor => Some("keyFor".to_string()),
                NativeFn::ParseInt => Some("parseInt".to_string()),
                NativeFn::ParseFloat => Some("parseFloat".to_string()),
                NativeFn::IsNaN => Some("isNaN".to_string()),
                NativeFn::IsFinite => Some("isFinite".to_string()),
                NativeFn::EncodeUri => Some("encodeURI".to_string()),
                NativeFn::DecodeUri => Some("decodeURI".to_string()),
                NativeFn::EncodeUriComponent => Some("encodeURIComponent".to_string()),
                NativeFn::DecodeUriComponent => Some("decodeURIComponent".to_string()),
                NativeFn::Escape => Some("escape".to_string()),
                NativeFn::Unescape => Some("unescape".to_string()),
                NativeFn::StructuredClone => Some("structuredClone".to_string()),
                NativeFn::RegExpTest(_) => Some("test".to_string()),
                NativeFn::RegExpExec(_) => Some("exec".to_string()),
                NativeFn::ProxyCtor => Some("Proxy".to_string()),
                _ => None,
            };
        }
        if let Some(h) = obj.as_host() {
            return match h {
                HostBuiltin::Object => Some("Object".to_string()),
                HostBuiltin::Array => Some("Array".to_string()),
                HostBuiltin::Promise => Some("Promise".to_string()),
                HostBuiltin::MapCtor => Some("Map".to_string()),
                HostBuiltin::SetCtor => Some("Set".to_string()),
                HostBuiltin::Uint8ArrayCtor => Some("Uint8Array".to_string()),
                HostBuiltin::Fetch => Some("fetch".to_string()),
                HostBuiltin::SetTimeout => Some("setTimeout".to_string()),
                HostBuiltin::QueueMicrotask => Some("queueMicrotask".to_string()),
                _ => None,
            };
        }
        None
    }

    pub(crate) fn is_builtin_ctor_with_prototype(&self, target: JsWord) -> bool {
        if let Some(h) = target.as_host() {
            return matches!(
                h,
                HostBuiltin::Object
                    | HostBuiltin::Array
                    | HostBuiltin::Promise
                    | HostBuiltin::MapCtor
                    | HostBuiltin::SetCtor
                    | HostBuiltin::Uint8ArrayCtor
            );
        }
        target.as_nat_id().is_some_and(|nid| {
            matches!(
                self.native_fns.get(nid as usize),
                Some(
                    NativeFn::DateCtor
                        | NativeFn::FunctionCtor
                        | NativeFn::ErrorCtor(_)
                        | NativeFn::ImageCtor
                        | NativeFn::RegExpCtor
                        | NativeFn::StringCtor
                        | NativeFn::NumberCtor
                        | NativeFn::BooleanCtor
                        | NativeFn::BigIntCtor
                        | NativeFn::IteratorCtor
                        | NativeFn::SymbolCtor
                )
            )
        })
    }
}
