//! Prototype tearoff allocation and bound host method lookup for non-objects.

use crate::constants::webapi::FN_METHODS;
use crate::html_dom::{Document, NodeKind};
use crate::nanbox::{HostBuiltin, JsWord};
use crate::reg_intrinsics::reg_webapi::is_singleton_class;
use crate::reg_vm::{BuiltInProtoKind, NativeFn, RegVm};
use crate::zero_js_ast::JsTrap;

const NODE_COMMON_METHODS: &[&str] = &[
    "setText",
    "getText",
    "cloneNode",
    "contains",
    "isSameNode",
    "isEqualNode",
    "hasChildNodes",
    "getRootNode",
    "appendChild",
    "removeChild",
    "insertBefore",
    "replaceChild",
    "addEventListener",
    "removeEventListener",
    "dispatchEvent",
    "hasOwnProperty",
    "toString",
    "valueOf",
    "isPrototypeOf",
    "propertyIsEnumerable",
];

const PARENT_NODE_METHODS: &[&str] = &[
    "append",
    "prepend",
    "replaceChildren",
    "querySelector",
    "querySelectorAll",
];

const DOC_OR_SHADOW_METHODS: &[&str] = &[
    "elementFromPoint",
    "elementsFromPoint",
    "getSelection",
    "getAnimations",
];

const SUBDOC_ONLY_METHODS: &[&str] = &[
    "getElementsByName",
    "createElement",
    "createElementNS",
    "createTextNode",
    "createComment",
    "createDocumentFragment",
    "importNode",
    "adoptNode",
    "createTreeWalker",
    "createRange",
    "createEvent",
    "createExpression",
    "evaluate",
    "hasFocus",
    "write",
    "writeln",
];

const DOC_OR_ELEM_METHODS: &[&str] = &["getElementsByTagName", "getElementsByClassName"];

const CHILD_NODE_METHODS: &[&str] = &["remove", "before", "after", "replaceWith"];

const CHAR_DATA_METHODS: &[&str] = &[
    "appendData",
    "deleteData",
    "insertData",
    "replaceData",
    "substringData",
];

const ELEM_ONLY_METHODS: &[&str] = &[
    "setValue",
    "getValue",
    "setStyle",
    "setAttribute",
    "getAttribute",
    "hasAttribute",
    "removeAttribute",
    "setAttributeNS",
    "getAttributeNS",
    "hasAttributeNS",
    "removeAttributeNS",
    "toggleAttribute",
    "getAttributeNames",
    "hasAttributes",
    "insertAdjacentHTML",
    "insertAdjacentElement",
    "insertAdjacentText",
    "matches",
    "closest",
    "attachShadow",
    "load",
    "pause",
    "focus",
    "blur",
    "click",
    "scrollIntoView",
    "scrollTo",
    "scroll",
    "play",
    "getBoundingClientRect",
    "getClientRects",
    "canPlayType",
];

fn find_method(table: &[&'static str], name: &str) -> Option<&'static str> {
    table.iter().find(|&&m| m == name).copied()
}

impl RegVm {
    pub(super) fn alloc_bound_tearoff(
        &mut self,
        kind: BuiltInProtoKind,
        method: &'static str,
        this_val: JsWord,
    ) -> Result<JsWord, JsTrap> {
        let tear = self.alloc_native(NativeFn::ProtoTearOff { kind, method })?;
        self.alloc_native(NativeFn::BoundFn {
            func: tear,
            this_val,
            bound_args: Vec::new(),
        })
    }

    pub(super) fn static_host_method_name(host: HostBuiltin, name: &str) -> Option<&'static str> {
        let table: &[&str] = match host {
            HostBuiltin::Object => &[
                "keys",
                "values",
                "entries",
                "assign",
                "freeze",
                "isFrozen",
                "seal",
                "isSealed",
                "preventExtensions",
                "isExtensible",
                "getOwnPropertyNames",
                "getOwnPropertySymbols",
                "getOwnPropertyDescriptor",
                "getOwnPropertyDescriptors",
                "defineProperty",
                "defineProperties",
                "getPrototypeOf",
                "setPrototypeOf",
                "hasOwn",
                "create",
                "fromEntries",
                "is",
            ],
            HostBuiltin::Array => &["isArray", "from", "of"],
            HostBuiltin::Promise => &[
                "resolve",
                "reject",
                "all",
                "allSettled",
                "any",
                "race",
                "withResolvers",
            ],
            HostBuiltin::Json => &["parse", "stringify"],
            HostBuiltin::Console => &[
                "log", "warn", "error", "info", "debug", "trace", "dir", "table", "time", "timeEnd",
                "group", "groupEnd", "assert", "clear",
            ],
            HostBuiltin::Crypto => &["sha256", "getRandomValues", "randomUUID"],
            HostBuiltin::Zero => &["parseHtml", "stealthClear"],
            HostBuiltin::Math => &[
                "abs", "floor", "ceil", "round", "sqrt", "min", "max", "sin", "cos", "tan", "asin",
                "acos", "atan", "atan2", "exp", "log", "log2", "log10", "trunc", "sign", "pow",
                "hypot", "imul", "clz32", "fround", "random",
            ],
            HostBuiltin::Location => &["toString", "assign", "replace", "reload"],
            HostBuiltin::Document => &[
                "getElementById",
                "querySelector",
                "querySelectorAll",
                "getElementsByTagName",
                "getElementsByClassName",
                "getElementsByName",
                "createElement",
                "createElementNS",
                "createTreeWalker",
                "createEvent",
                "createRange",
                "createExpression",
                "evaluate",
                "elementFromPoint",
                "elementsFromPoint",
                "getAnimations",
                "createTextNode",
                "createDocumentFragment",
                "createComment",
                "importNode",
                "adoptNode",
                "addEventListener",
                "removeEventListener",
                "dispatchEvent",
                "hasFocus",
                "getSelection",
                "write",
                "writeln",
            ],
            HostBuiltin::Window => &[
                "addEventListener",
                "removeEventListener",
                "dispatchEvent",
                "matchMedia",
                "getComputedStyle",
                "scrollTo",
                "scroll",
                "scrollBy",
                "focus",
                "blur",
                "requestIdleCallback",
                "cancelIdleCallback",
                "setInterval",
                "getSelection",
                "postMessage",
            ],
            _ => return None,
        };
        table.iter().find(|&&m| m == name).copied()
    }

    fn callable_host_fn_method(host: HostBuiltin, name: &str) -> Option<&'static str> {
        let callable = matches!(
            host,
            HostBuiltin::Fetch
                | HostBuiltin::BlindFetch
                | HostBuiltin::SetTimeout
                | HostBuiltin::QueueMicrotask
                | HostBuiltin::Object
                | HostBuiltin::Array
                | HostBuiltin::Promise
                | HostBuiltin::MapCtor
                | HostBuiltin::SetCtor
                | HostBuiltin::Uint8ArrayCtor
        );
        if !callable {
            return None;
        }
        FN_METHODS.iter().find(|&&m| m == name).copied()
    }

    pub(crate) fn find_nat_ctor_word<F>(&self, global_name: &str, pred: F) -> Option<JsWord>
    where
        F: Fn(&NativeFn) -> bool,
    {
        if let Some(sym) = self.syms.get(global_name) {
            if let Some(&w) = self.globals.get(&sym) {
                if let Some(nid) = w.as_nat_id() {
                    if self.native_fns.get(nid as usize).is_some_and(&pred) {
                        return Some(w);
                    }
                }
            }
        }
        self.native_fns
            .iter()
            .position(pred)
            .map(|i| JsWord::from_nat_id(i as u32))
    }

    fn lookup_elem_tearoff_name(
        &self,
        eid: u32,
        name: &str,
        doc: Option<&Document>,
    ) -> Option<&'static str> {
        if let Some(m) = find_method(NODE_COMMON_METHODS, name) {
            return Some(m);
        }
        let d = doc.unwrap_or(&self.detached_dom);
        let id = eid as usize;
        let is_subdoc = d.is_document_node(id);
        let is_shadow = d.is_shadow_root(id);
        let is_frag = d.is_document_fragment(id);
        let is_elem = d.element(id).is_some();
        let is_char_data = d.comment_data(id).is_some()
            || matches!(d.node(id).map(|n| &n.kind), Some(NodeKind::Text(_)));

        if (is_subdoc || is_shadow || is_frag || is_elem)
            && find_method(PARENT_NODE_METHODS, name).is_some()
        {
            return find_method(PARENT_NODE_METHODS, name);
        }
        if name == "getElementById" && (is_subdoc || is_shadow || is_frag) {
            return Some("getElementById");
        }
        if (is_subdoc || is_shadow) && find_method(DOC_OR_SHADOW_METHODS, name).is_some() {
            return find_method(DOC_OR_SHADOW_METHODS, name);
        }
        if is_subdoc {
            if let Some(m) = find_method(SUBDOC_ONLY_METHODS, name) {
                return Some(m);
            }
        }
        if (is_subdoc || is_elem) && find_method(DOC_OR_ELEM_METHODS, name).is_some() {
            return find_method(DOC_OR_ELEM_METHODS, name);
        }
        if (is_elem || is_char_data) && find_method(CHILD_NODE_METHODS, name).is_some() {
            return find_method(CHILD_NODE_METHODS, name);
        }
        if is_char_data {
            if let Some(m) = find_method(CHAR_DATA_METHODS, name) {
                return Some(m);
            }
        }
        if is_elem {
            return find_method(ELEM_ONLY_METHODS, name);
        }
        None
    }

    pub(crate) fn get_proto_tearoff_for_non_obj(
        &mut self,
        obj: JsWord,
        name: &str,
        doc: Option<&Document>,
    ) -> Result<Option<JsWord>, JsTrap> {
        if let Some(host) = obj.as_host() {
            if let Some(m) = Self::static_host_method_name(host, name) {
                return Ok(Some(self.alloc_bound_tearoff(
                    BuiltInProtoKind::Object,
                    m,
                    obj,
                )?));
            }
            if name == "constructor" && Self::callable_host_fn_method(host, "toString").is_some() {
                if let Some(fw) =
                    self.find_nat_ctor_word("Function", |f| matches!(f, NativeFn::FunctionCtor))
                {
                    return Ok(Some(fw));
                }
            }
            if let Some(m) = Self::callable_host_fn_method(host, name) {
                return Ok(Some(self.alloc_native(NativeFn::ProtoTearOff {
                    kind: BuiltInProtoKind::Function,
                    method: m,
                })?));
            }
            if let Some(&m) = [
                "hasOwnProperty",
                "valueOf",
                "isPrototypeOf",
                "propertyIsEnumerable",
                "toString",
            ]
            .iter()
            .find(|&&m| m == name)
            {
                return Ok(Some(self.alloc_native(NativeFn::ProtoTearOff {
                    kind: BuiltInProtoKind::Object,
                    method: m,
                })?));
            }
            return Ok(None);
        }
        if let Some(nid) = obj.as_nat_id() {
            match self.native_fns.get(nid as usize) {
                Some(NativeFn::DateCtor) if name == "now" => {
                    return Ok(Some(self.alloc_bound_tearoff(
                        BuiltInProtoKind::Object,
                        "now",
                        obj,
                    )?));
                }
                Some(NativeFn::StringCtor) if name == "fromCharCode" => {
                    return Ok(Some(self.alloc_bound_tearoff(
                        BuiltInProtoKind::Object,
                        "fromCharCode",
                        obj,
                    )?));
                }
                Some(NativeFn::NumberCtor) => {
                    if name == "parseInt" {
                        return Ok(Some(self.alloc_native(NativeFn::ParseInt)?));
                    }
                    if name == "parseFloat" {
                        return Ok(Some(self.alloc_native(NativeFn::ParseFloat)?));
                    }
                    if let Some(&m) = ["isNaN", "isFinite", "isInteger", "isSafeInteger"]
                        .iter()
                        .find(|&&m| m == name)
                    {
                        return Ok(Some(self.alloc_bound_tearoff(
                            BuiltInProtoKind::Object,
                            m,
                            obj,
                        )?));
                    }
                }
                _ => {}
            }
        }
        let ctor = if obj.as_arr_id().is_some() {
            Some(JsWord::from_host(HostBuiltin::Array))
        } else if obj.as_u8a_id().is_some() {
            Some(JsWord::from_host(HostBuiltin::Uint8ArrayCtor))
        } else if obj.as_prom_id().is_some() {
            Some(JsWord::from_host(HostBuiltin::Promise))
        } else if obj.as_map_id().is_some() {
            Some(JsWord::from_host(HostBuiltin::MapCtor))
        } else if obj.as_set_id().is_some() {
            Some(JsWord::from_host(HostBuiltin::SetCtor))
        } else if obj.as_str_id().is_some() {
            self.find_nat_ctor_word("String", |f| matches!(f, NativeFn::StringCtor))
        } else if obj.is_number() {
            self.find_nat_ctor_word("Number", |f| matches!(f, NativeFn::NumberCtor))
        } else if obj == JsWord::TRUE || obj == JsWord::FALSE {
            self.find_nat_ctor_word("Boolean", |f| matches!(f, NativeFn::BooleanCtor))
        } else if obj.is_bigint() {
            self.find_nat_ctor_word("BigInt", |f| matches!(f, NativeFn::BigIntCtor))
        } else {
            None
        };
        if let Some(c) = ctor {
            if let Some(poid) = self.resolve_proto_prop_mut(c)?.and_then(|w| w.as_obj_id()) {
                return self.get_builtin_proto_method_mut(poid, name);
            }
        }
        if let Some(eid) = obj.as_elem_id() {
            if let Some(m) = self.lookup_elem_tearoff_name(eid, name, doc) {
                let kind = if m == "toString" {
                    BuiltInProtoKind::Document
                } else {
                    BuiltInProtoKind::Object
                };
                return Ok(Some(self.alloc_bound_tearoff(kind, m, obj)?));
            }
            return Ok(None);
        }
        let is_reflect_obj = obj.as_nat_id().is_some_and(|nid| {
            matches!(self.native_fns.get(nid as usize), Some(NativeFn::ReflectObj))
        });
        if let Some(cid) = obj.as_class_id() {
            if is_singleton_class(self, cid) {
                if let Some(m) =
                    crate::reg_intrinsics::reg_webapi::webapi_singleton_method_name(self, cid, name)
                {
                    return Ok(Some(self.alloc_native(NativeFn::ProtoTearOff {
                        kind: BuiltInProtoKind::WebClass(cid),
                        method: m,
                    })?));
                }
                if let Some(&m) = [
                    "toString",
                    "hasOwnProperty",
                    "valueOf",
                    "isPrototypeOf",
                    "propertyIsEnumerable",
                ]
                .iter()
                .find(|&&m| m == name)
                {
                    return Ok(Some(self.alloc_bound_tearoff(
                        BuiltInProtoKind::Object,
                        m,
                        obj,
                    )?));
                }
            }
        }
        if (obj.as_func_id().is_some()
            || (obj.as_nat_id().is_some() && !is_reflect_obj)
            || obj.as_class_id().is_some_and(|cid| !is_singleton_class(self, cid)))
            && name != "prototype"
        {
            if name == "constructor" {
                if let Some(fw) =
                    self.find_nat_ctor_word("Function", |f| matches!(f, NativeFn::FunctionCtor))
                {
                    return Ok(Some(fw));
                }
            }
            if let Some(&m) = FN_METHODS.iter().find(|&&m| m == name) {
                return Ok(Some(self.alloc_native(NativeFn::ProtoTearOff {
                    kind: BuiltInProtoKind::Function,
                    method: m,
                })?));
            }
            if let Some(&m) = [
                "hasOwnProperty",
                "valueOf",
                "isPrototypeOf",
                "propertyIsEnumerable",
            ]
            .iter()
            .find(|&&m| m == name)
            {
                return Ok(Some(self.alloc_bound_tearoff(
                    BuiltInProtoKind::Object,
                    m,
                    obj,
                )?));
            }
        }
        if is_reflect_obj {
            if let Some(&m) = [
                "toString",
                "hasOwnProperty",
                "valueOf",
                "isPrototypeOf",
                "propertyIsEnumerable",
            ]
            .iter()
            .find(|&&m| m == name)
            {
                return Ok(Some(self.alloc_bound_tearoff(
                    BuiltInProtoKind::Object,
                    m,
                    obj,
                )?));
            }
        }
        Ok(None)
    }
}
