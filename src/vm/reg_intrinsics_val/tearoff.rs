//! Prototype tearoff allocation and bound host method lookup for non-objects.

use crate::constants::webapi::FN_METHODS;
use crate::html_dom::Document;
use crate::nanbox::{HostBuiltin, JsWord};
use crate::reg_intrinsics::reg_webapi::is_singleton_class;
use crate::reg_vm::{BuiltInProtoKind, NativeFn, RegVm};
use crate::zero_js_ast::JsTrap;

const LEGACY_ELEM_METHODS: &[&str] =
    &["setText", "getText", "setValue", "getValue", "setStyle"];

const DOC_OR_SHADOW_LEGACY_METHODS: &[&str] = &["getSelection"];

const SVG_GEOM_METHODS: &[&str] = &[
    "getBBox",
    "getComputedTextLength",
    "getTotalLength",
    "getPointAtLength",
];

const OBJ_PROTO_METHODS: &[&str] = &[
    "hasOwnProperty",
    "toString",
    "toLocaleString",
    "valueOf",
    "isPrototypeOf",
    "propertyIsEnumerable",
    "__defineGetter__",
    "__defineSetter__",
    "__lookupGetter__",
    "__lookupSetter__",
];

impl RegVm {
    pub(crate) fn alloc_bound_tearoff(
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

    pub(crate) fn find_object_proto_method(name: &str) -> Option<&'static str> {
        OBJ_PROTO_METHODS.iter().find(|&&m| m == name).copied()
    }

    fn is_svg_geom_elem(d: &Document, id: usize, method: &str) -> bool {
        let Some(el) = d.element(id) else {
            return false;
        };
        let t = el.tag.as_str();
        match method {
            "getComputedTextLength" => {
                t.eq_ignore_ascii_case("text")
                    || t.eq_ignore_ascii_case("tspan")
                    || t.eq_ignore_ascii_case("textPath")
            }
            "getTotalLength" | "getPointAtLength" => {
                t.eq_ignore_ascii_case("path")
                    || t.eq_ignore_ascii_case("rect")
                    || t.eq_ignore_ascii_case("circle")
                    || t.eq_ignore_ascii_case("ellipse")
                    || t.eq_ignore_ascii_case("line")
                    || t.eq_ignore_ascii_case("polyline")
                    || t.eq_ignore_ascii_case("polygon")
            }
            "getBBox" => {
                if t.eq_ignore_ascii_case("a") {
                    return std::iter::successors(d.node(id).and_then(|n| n.parent), |&p| {
                        d.node(p).and_then(|n| n.parent)
                    })
                    .take(64)
                    .any(|p| d.element(p).is_some_and(|pe| pe.tag.eq_ignore_ascii_case("svg")));
                }
                t.eq_ignore_ascii_case("svg")
                    || t.eq_ignore_ascii_case("g")
                    || t.eq_ignore_ascii_case("path")
                    || t.eq_ignore_ascii_case("rect")
                    || t.eq_ignore_ascii_case("circle")
                    || t.eq_ignore_ascii_case("ellipse")
                    || t.eq_ignore_ascii_case("line")
                    || t.eq_ignore_ascii_case("polyline")
                    || t.eq_ignore_ascii_case("polygon")
                    || t.eq_ignore_ascii_case("text")
                    || t.eq_ignore_ascii_case("tspan")
                    || t.eq_ignore_ascii_case("textPath")
                    || t.eq_ignore_ascii_case("foreignObject")
                    || t.eq_ignore_ascii_case("use")
                    || t.eq_ignore_ascii_case("image")
                    || t.eq_ignore_ascii_case("switch")
                    || t.eq_ignore_ascii_case("symbol")
            }
            _ => false,
        }
    }

    fn find_or_alloc_proto_tearoff(
        &mut self,
        kind: BuiltInProtoKind,
        method: &'static str,
    ) -> Result<JsWord, JsTrap> {
        if let Some(idx) = self.native_fns.iter().position(|f| {
            matches!(
                f,
                NativeFn::ProtoTearOff { kind: k, method: m } if *k == kind && *m == method
            )
        }) {
            return Ok(JsWord::from_nat_id(idx as u32));
        }
        self.alloc_native(NativeFn::ProtoTearOff { kind, method })
    }

    pub(crate) fn resolve_object_proto_tearoff(
        &mut self,
        method: &'static str,
    ) -> Result<JsWord, JsTrap> {
        if let Some(obj_proto_oid) = self
            .resolve_proto_prop_mut(JsWord::from_host(HostBuiltin::Object))?
            .and_then(|w| w.as_obj_id())
        {
            if let Some(mw) = self.get_builtin_proto_method_mut(obj_proto_oid, method)? {
                return Ok(mw);
            }
        }
        self.find_or_alloc_proto_tearoff(BuiltInProtoKind::Object, method)
    }

    pub(crate) fn static_host_method_name(host: HostBuiltin, name: &str) -> Option<&'static str> {
        let table = crate::reg_intrinsics::builtin_mop::static_host_method_table(host);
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
        let norm_name = crate::reg_intrinsics::normalize_builtin_method_name(name);
        FN_METHODS.iter().find(|&&m| m == norm_name).copied()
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

    fn lookup_webidl_dag_method(iface: &str, name: &str) -> Option<(&'static str, &'static str)> {
        crate::webapi::webidl_table::dag_walk_find(iface, |idx, owner_iface| {
            let start = crate::webapi::webidl_table::WEBIDL_METHODS
                .partition_point(|&(i, _)| usize::from(i) < idx);
            for &(i, span) in &crate::webapi::webidl_table::WEBIDL_METHODS[start..] {
                if usize::from(i) != idx {
                    break;
                }
                let m = crate::webapi::webidl_table::pool_str(span);
                if m == name {
                    return Some((owner_iface, m));
                }
            }
            None
        })
    }

    fn resolve_dom_proto_method(
        &mut self,
        owner_iface: &'static str,
        method: &'static str,
    ) -> Result<JsWord, JsTrap> {
        let ctor_w = self
            .syms
            .get(owner_iface)
            .and_then(|s| self.globals.get(&s))
            .copied();
        if let Some(cw) = ctor_w.filter(|w| w.as_class_id().is_some()) {
            if let Some(poid) = self.resolve_proto_prop_mut(cw)?.and_then(|w| w.as_obj_id()) {
                if let Some(mw) = self.get_builtin_proto_method_mut(poid, method)? {
                    return Ok(mw);
                }
            }
        }
        let kind = ctor_w
            .and_then(|w| w.as_class_id())
            .map(BuiltInProtoKind::WebClass)
            .unwrap_or_else(|| {
                if method == "toString" {
                    BuiltInProtoKind::Document
                } else {
                    BuiltInProtoKind::Object
                }
            });
        self.find_or_alloc_proto_tearoff(kind, method)
    }

    pub(crate) fn get_proto_tearoff_for_non_obj(
        &mut self,
        obj: JsWord,
        name: &str,
        doc: Option<&Document>,
    ) -> Result<Option<JsWord>, JsTrap> {
        if let Some(host) = obj.as_host() {
            if host == HostBuiltin::Document {
                if let Some((owner_iface, m)) = Self::lookup_webidl_dag_method("HTMLDocument", name) {
                    return Ok(Some(self.resolve_dom_proto_method(owner_iface, m)?));
                }
                if let Some(&m) = DOC_OR_SHADOW_LEGACY_METHODS.iter().find(|&&m| m == name) {
                    return Ok(Some(self.alloc_bound_tearoff(
                        BuiltInProtoKind::Object,
                        m,
                        obj,
                    )?));
                }
            } else if host == HostBuiltin::Navigator {
                if let Some(m) = Self::static_host_method_name(host, name) {
                    return Ok(Some(self.resolve_dom_proto_method("Navigator", m)?));
                }
            } else if let Some(m) = Self::static_host_method_name(host, name) {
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
            if let Some(m) = Self::find_object_proto_method(name) {
                return Ok(Some(self.resolve_object_proto_tearoff(m)?));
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
                Some(NativeFn::IteratorCtor) if name == "from" => {
                    return Ok(Some(self.alloc_native(NativeFn::ProtoTearOff {
                        kind: BuiltInProtoKind::Iterator,
                        method: "__static_from",
                    })?));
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
        } else if obj.as_str_id().is_some_and(|sid| self.sym_descs.contains_key(&sid)) {
            self.find_nat_ctor_word("Symbol", |f| matches!(f, NativeFn::SymbolCtor))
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
            let mut cur = self.resolve_proto_prop_mut(c)?.and_then(|w| w.as_obj_id());
            for _ in 0..4 {
                let Some(poid) = cur else { break };
                if let Some(mw) = self.get_builtin_proto_method_mut(poid, name)? {
                    return Ok(Some(mw));
                }
                cur = self.objects.get(poid as usize).and_then(|o| o.proto);
            }
            return Ok(None);
        }
        if let Some(eid) = obj.as_elem_id() {
            let iface = self.elem_webidl_iface_name(eid, doc);
            if let Some((owner_iface, m)) = Self::lookup_webidl_dag_method(iface, name) {
                return Ok(Some(self.resolve_dom_proto_method(owner_iface, m)?));
            }
            if let Some(&m) = SVG_GEOM_METHODS.iter().find(|&&m| m == name) {
                let d = doc.unwrap_or(&self.detached_dom);
                if Self::is_svg_geom_elem(d, eid as usize, m) {
                    let kind = self
                        .syms
                        .get("Element")
                        .and_then(|s| self.globals.get(&s))
                        .and_then(|w| w.as_class_id())
                        .map_or(BuiltInProtoKind::Object, BuiltInProtoKind::WebClass);
                    return Ok(Some(self.find_or_alloc_proto_tearoff(kind, m)?));
                }
            }
            if let Some(&m) = LEGACY_ELEM_METHODS.iter().find(|&&m| m == name) {
                return Ok(Some(self.alloc_bound_tearoff(
                    BuiltInProtoKind::Object,
                    m,
                    obj,
                )?));
            }
            if matches!(iface, "HTMLDocument" | "XMLDocument" | "Document" | "ShadowRoot") {
                if let Some(&m) = DOC_OR_SHADOW_LEGACY_METHODS.iter().find(|&&m| m == name) {
                    return Ok(Some(self.alloc_bound_tearoff(
                        BuiltInProtoKind::Object,
                        m,
                        obj,
                    )?));
                }
            }
            if let Some(&m) = OBJ_PROTO_METHODS.iter().find(|&&m| m == name) {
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
            let norm_name = crate::reg_intrinsics::normalize_builtin_method_name(name);
            if let Some(&m) = FN_METHODS.iter().find(|&&m| m == norm_name) {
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
