//! Single-chokepoint algebraic capability lattice: `(CapTier x CapEffect) -> Result<(), JsTrap>`.
use crate::constants::webapi::CLS_ELEMENT;
use crate::nanbox::{HostBuiltin, JsWord, ProtoTier};
use crate::reg_vm::{BuiltInProtoKind, NativeFn, RegVm};
use crate::zero_js_ast::JsTrap;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct SpecIntrinsicProto {
    pub(crate) allows_tostringtag_str: bool,
    pub(crate) deletable_builtins: bool,
    pub(crate) writable_builtins: bool,
}

const ECMA_INTRINSIC_LOCKED: SpecIntrinsicProto = SpecIntrinsicProto {
    allows_tostringtag_str: false,
    deletable_builtins: false,
    writable_builtins: false,
};

const ECMA_INTRINSIC_TAGGED: SpecIntrinsicProto = SpecIntrinsicProto {
    allows_tostringtag_str: true,
    deletable_builtins: false,
    writable_builtins: false,
};

const ECMA_INTRINSIC_FUNCTION: SpecIntrinsicProto = SpecIntrinsicProto {
    allows_tostringtag_str: false,
    deletable_builtins: true,
    writable_builtins: true,
};

pub(crate) const fn spec_intrinsic_proto(kind: BuiltInProtoKind) -> SpecIntrinsicProto {
    match kind {
        BuiltInProtoKind::Function => ECMA_INTRINSIC_FUNCTION,
        BuiltInProtoKind::Promise
        | BuiltInProtoKind::Symbol
        | BuiltInProtoKind::Map
        | BuiltInProtoKind::Set
        | BuiltInProtoKind::BigInt
        | BuiltInProtoKind::TypedArray
        | BuiltInProtoKind::Uint8Array
        | BuiltInProtoKind::Iterator
        | BuiltInProtoKind::Document
        | BuiltInProtoKind::WebClass(_) => ECMA_INTRINSIC_TAGGED,
        BuiltInProtoKind::Object
        | BuiltInProtoKind::Array
        | BuiltInProtoKind::String
        | BuiltInProtoKind::Number
        | BuiltInProtoKind::Boolean
        | BuiltInProtoKind::RegExp
        | BuiltInProtoKind::Date
        | BuiltInProtoKind::Error => ECMA_INTRINSIC_LOCKED,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CapTier {
    WindowGlobal,
    PrimordialCore,
    WebIdlIface,
    HostCallable,
    UserMutable,
    Proxy,
    Primitive,
}

#[derive(Clone, Copy, Debug)]
pub(crate) enum CapEffect<'a> {
    ReadDunderProto,
    InOp(&'a str),
    WriteProp { name: &'a str, val: Option<JsWord> },
    DefineDataProp { name: &'a str, val: Option<JsWord> },
    DefineAccessorProp { name: &'a str },
    DeleteProp(&'a str),
    SetProto { proto: JsWord, is_obj_lit: bool },
    PreventExtensions,
}

impl RegVm {
    pub(crate) fn cap_tier(&self, obj: JsWord) -> CapTier {
        if let Some(host) = obj.as_host() {
            return match host {
                HostBuiltin::Window => CapTier::WindowGlobal,
                HostBuiltin::Object
                | HostBuiltin::Array
                | HostBuiltin::Promise
                | HostBuiltin::MapCtor
                | HostBuiltin::SetCtor
                | HostBuiltin::Uint8ArrayCtor => CapTier::PrimordialCore,
                HostBuiltin::Document | HostBuiltin::Location | HostBuiltin::Navigator => {
                    CapTier::WebIdlIface
                }
                HostBuiltin::SetTimeout
                | HostBuiltin::QueueMicrotask
                | HostBuiltin::Fetch
                | HostBuiltin::BlindFetch
                | HostBuiltin::Console
                | HostBuiltin::Math
                | HostBuiltin::Json
                | HostBuiltin::Crypto
                | HostBuiltin::Zero => CapTier::HostCallable,
            };
        }
        if let Some(nid) = obj.as_nat_id() {
            return match self.native_fns.get(nid as usize) {
                Some(
                    NativeFn::DateCtor
                    | NativeFn::FunctionCtor
                    | NativeFn::ErrorCtor(_)
                    | NativeFn::RegExpCtor
                    | NativeFn::StringCtor
                    | NativeFn::NumberCtor
                    | NativeFn::BooleanCtor
                    | NativeFn::BigIntCtor
                    | NativeFn::IteratorCtor
                    | NativeFn::SymbolCtor
                    | NativeFn::ProxyCtor,
                ) => CapTier::PrimordialCore,
                _ => CapTier::HostCallable,
            };
        }
        if let Some(oid) = obj.as_obj_id() {
            if self.proxy_targets.contains_key(&oid) {
                return CapTier::Proxy;
            }
            return match self.objects.get(oid as usize).map(|o| o.proto_tier) {
                Some(ProtoTier::PrimordialCore) => CapTier::PrimordialCore,
                Some(ProtoTier::WebIdlIface) => CapTier::WebIdlIface,
                Some(ProtoTier::UserCtor) | None => CapTier::UserMutable,
            };
        }
        if obj.as_elem_id().is_some() {
            return CapTier::WebIdlIface;
        }
        if obj.as_class_id().is_some() {
            return if self.is_user_class(obj).is_some() {
                CapTier::UserMutable
            } else {
                CapTier::WebIdlIface
            };
        }
        if let Some(fid) = obj.as_func_id() {
            return if (fid as usize) >= self.builtin_closure_count {
                CapTier::UserMutable
            } else {
                CapTier::HostCallable
            };
        }
        if obj.as_arr_id().is_some()
            || obj.as_u8a_id().is_some()
            || obj.as_map_id().is_some()
            || obj.as_set_id().is_some()
            || obj.as_prom_id().is_some()
        {
            return CapTier::UserMutable;
        }
        CapTier::Primitive
    }

    pub(crate) fn is_mutable_user_obj_oid(&self, oid: u32) -> bool {
        !self.proxy_targets.contains_key(&oid)
            && !self.is_intrinsic_proto(oid as usize)
            && self.objects.get(oid as usize).is_some_and(|o| {
                o.proto_tier == ProtoTier::UserCtor
                    && !o.sealed_proto
                    && !o.frozen
                    && o.class_id
                        .is_none_or(|cid| self.is_user_class(JsWord::from_class_id(cid)).is_some())
            })
    }

    fn is_web_wrapper_oid(&self, oid: u32) -> bool {
        self.objects.get(oid as usize).is_some_and(|o| {
            o.class_id
                .is_some_and(|cid| self.is_user_class(JsWord::from_class_id(cid)).is_none())
        })
    }

    pub(crate) fn guard_capability(&self, obj: JsWord, effect: CapEffect<'_>) -> Result<(), JsTrap> {
        let tier = self.cap_tier(obj);
        match (tier, effect) {
            (CapTier::WindowGlobal | CapTier::Proxy, CapEffect::ReadDunderProto) => {
                Err(JsTrap::PrototypePollutionBlocked)
            }
            (CapTier::Primitive, CapEffect::ReadDunderProto) => {
                if obj.is_nullish() {
                    Err(JsTrap::PrototypePollutionBlocked)
                } else {
                    Ok(())
                }
            }
            (CapTier::UserMutable | CapTier::WebIdlIface, CapEffect::ReadDunderProto) => {
                if obj.as_obj_id().is_some_and(|oid| self.is_web_wrapper_oid(oid)) {
                    Err(JsTrap::PrototypePollutionBlocked)
                } else {
                    Ok(())
                }
            }
            (_, CapEffect::ReadDunderProto) => Ok(()),

            (CapTier::WindowGlobal, CapEffect::InOp(name)) => {
                if matches!(name, "__proto__" | "constructor") {
                    Err(JsTrap::PrototypePollutionBlocked)
                } else {
                    Ok(())
                }
            }
            (_, CapEffect::InOp(_)) => Ok(()),

            (_, CapEffect::PreventExtensions) => Ok(()),

            (
                CapTier::WindowGlobal | CapTier::PrimordialCore | CapTier::HostCallable | CapTier::Proxy,
                CapEffect::SetProto { .. },
            ) => Err(JsTrap::PrototypePollutionBlocked),

            (CapTier::WebIdlIface, CapEffect::SetProto { proto, .. }) => {
                if (obj.as_elem_id().is_some() && self.is_allowed_user_proto_target(proto))
                    || (obj.as_obj_id().is_none() && obj.as_elem_id().is_none())
                {
                    Ok(())
                } else {
                    Err(JsTrap::PrototypePollutionBlocked)
                }
            }
            (CapTier::UserMutable, CapEffect::SetProto { proto, is_obj_lit }) => {
                self.guard_set_proto_user_mutable(obj, proto, is_obj_lit)
            }
            (CapTier::Primitive, CapEffect::SetProto { .. }) => Ok(()),

            (CapTier::UserMutable, CapEffect::DefineDataProp { name: "__proto__", .. })
                if obj.as_obj_id().is_some_and(|oid| self.is_mutable_user_obj_oid(oid)) =>
            {
                Ok(())
            }

            (CapTier::PrimordialCore, CapEffect::DeleteProp(name)) => {
                if let Some(oid) = obj.as_obj_id() {
                    self.guard_intrinsic_desc(oid, name, None, true)
                } else {
                    self.guard_prop_write_tier(tier, obj, name, None)
                }
            }
            (CapTier::WebIdlIface, CapEffect::DeleteProp(name))
                if obj.as_obj_id().is_some_and(|oid| self.is_webidl_builtin_method(oid, name)) =>
            {
                Err(JsTrap::PrototypePollutionBlocked)
            }

            (tier, CapEffect::WriteProp { name, val } | CapEffect::DefineDataProp { name, val }) => {
                self.guard_prop_write_tier(tier, obj, name, val)
            }
            (tier, CapEffect::DefineAccessorProp { name } | CapEffect::DeleteProp(name)) => {
                self.guard_prop_write_tier(tier, obj, name, None)
            }
        }
    }

    fn is_webidl_builtin_method(&self, oid: u32, name: &str) -> bool {
        if self.is_existing_primordial_builtin_prop(oid, name) {
            return true;
        }
        let Some(&BuiltInProtoKind::WebClass(cid)) = self.builtin_proto_kinds.get(&oid) else {
            return false;
        };
        self.syms
            .get(name)
            .is_some_and(|sym| self.lookup_class_method(cid, sym).is_some())
            || crate::reg_intrinsics::reg_webapi::webapi_class_method_name(self, cid, name)
                .is_some()
            || (self
                .classes
                .get(cid as usize)
                .is_some_and(|c| self.syms.resolve(c.name) == CLS_ELEMENT)
                && crate::webapi::webapi_elem::elem_ns_method_name(name).is_some())
    }

    fn guard_set_proto_user_mutable(
        &self,
        obj: JsWord,
        proto: JsWord,
        is_obj_lit: bool,
    ) -> Result<(), JsTrap> {
        if proto.as_host() == Some(HostBuiltin::Window)
            || proto.as_obj_id().is_some_and(|p| self.proxy_targets.contains_key(&p))
        {
            return Err(JsTrap::PrototypePollutionBlocked);
        }
        if let Some(oid) = obj.as_obj_id() {
            let is_locked = self.is_intrinsic_proto(oid as usize)
                || self.objects.get(oid as usize).is_some_and(|o| o.sealed_proto || o.frozen);
            if is_locked {
                return Err(JsTrap::PrototypePollutionBlocked);
            }
            if is_obj_lit {
                if let Some(poid) = proto.as_obj_id() {
                    let ok = !self.proxy_targets.contains_key(&poid)
                        && self.objects.get(poid as usize).is_some_and(|po| {
                            po.proto_tier == ProtoTier::UserCtor
                                || self.builtin_proto_kinds.get(&poid)
                                    == Some(&BuiltInProtoKind::Error)
                        });
                    return if ok {
                        Ok(())
                    } else {
                        Err(JsTrap::PrototypePollutionBlocked)
                    };
                }
                return Ok(());
            }
            if self.is_web_wrapper_oid(oid) && !self.is_allowed_user_proto_target(proto) {
                return Err(JsTrap::PrototypePollutionBlocked);
            }
            return Ok(());
        }
        if self.user_ctor_key(obj).is_some() {
            if self.is_callable_props_locked(obj) {
                return Err(JsTrap::PrototypePollutionBlocked);
            }
            let is_prim = proto == JsWord::UNDEFINED
                || proto.is_number()
                || proto.is_bigint()
                || proto == JsWord::TRUE
                || proto == JsWord::FALSE
                || proto.as_str_id().is_some();
            let is_fn_user_obj =
                self.is_user_closure(obj).is_some() && self.is_plain_user_obj_proto(proto);
            return if proto == JsWord::NULL
                || self.is_allowed_super_ctor_proto(proto)
                || is_fn_user_obj
                || is_prim
            {
                Ok(())
            } else {
                Err(JsTrap::PrototypePollutionBlocked)
            };
        }
        if obj.as_u8a_id().is_some() {
            return if self.is_allowed_user_proto_obj(proto)
                || self.is_allowed_user_proto_target(proto)
            {
                Ok(())
            } else {
                Err(JsTrap::PrototypePollutionBlocked)
            };
        }
        if obj.as_arr_id().is_some() {
            let locked = self.is_callable_props_locked(obj) || !self.is_extensible_word(obj);
            return if !locked
                && (self.is_allowed_user_proto_obj(proto)
                    || self.is_allowed_user_proto_target(proto))
            {
                Ok(())
            } else {
                Err(JsTrap::PrototypePollutionBlocked)
            };
        }
        Err(JsTrap::PrototypePollutionBlocked)
    }

    fn is_plain_str_word(&self, w: JsWord) -> bool {
        w.as_str_id()
            .is_some_and(|sid| !self.sym_descs.contains_key(&sid))
    }

    fn is_tostringtag_key(name: &str) -> bool {
        crate::reg_intrinsics::normalize_builtin_method_name(name)
            == "Symbol(Symbol.toStringTag)"
    }

    fn spec_for_proto_oid(&self, oid: u32) -> SpecIntrinsicProto {
        self.builtin_proto_kinds
            .get(&oid)
            .copied()
            .map_or(ECMA_INTRINSIC_LOCKED, spec_intrinsic_proto)
    }

    /// Uniform ECMA-262 Sec. 10.1.6-10.1.10 descriptor transition guard for intrinsic prototypes.
    pub(crate) fn guard_intrinsic_desc(
        &self,
        oid: u32,
        name: &str,
        val: Option<JsWord>,
        is_delete: bool,
    ) -> Result<(), JsTrap> {
        if matches!(name, "__proto__" | "constructor") {
            return Err(JsTrap::PrototypePollutionBlocked);
        }
        let spec = self.spec_for_proto_oid(oid);
        if Self::is_tostringtag_key(name) {
            if !is_delete
                && spec.allows_tostringtag_str
                && val.is_some_and(|v| self.is_plain_str_word(v))
            {
                return Ok(());
            }
            return Err(JsTrap::PrototypePollutionBlocked);
        }
        let existing = self.is_existing_primordial_builtin_prop(oid, name);
        let allowed = if is_delete {
            spec.deletable_builtins
        } else {
            spec.writable_builtins
        };
        if existing && allowed {
            Ok(())
        } else {
            Err(JsTrap::PrototypePollutionBlocked)
        }
    }

    /// Returns true when an intrinsic prototype slot write is permitted on raw slots.
    pub(crate) fn allows_intrinsic_raw_write(&self, oid: u32, prop: &str, val: JsWord) -> bool {
        let spec = self.spec_for_proto_oid(oid);
        (spec.writable_builtins && self.is_existing_primordial_builtin_prop(oid, prop))
            || (spec.allows_tostringtag_str
                && Self::is_tostringtag_key(prop)
                && self.is_plain_str_word(val))
    }

    /// Applies an authorized ECMA-262 Sec. 10.1 descriptor slot write on an intrinsic prototype.
    pub(crate) fn write_intrinsic_slot_if_permitted(
        &mut self,
        oid: u32,
        prop: &str,
        sym: crate::nanbox::SymId,
        val: JsWord,
    ) -> Result<(), JsTrap> {
        if self.allows_intrinsic_raw_write(oid, prop, val) {
            self.write_obj_slot_sym_raw(oid, sym, val)
        } else {
            self.set_obj_slot_sym(oid, sym, val)
        }
    }

    fn guard_prop_write_tier(
        &self,
        tier: CapTier,
        obj: JsWord,
        name: &str,
        val: Option<JsWord>,
    ) -> Result<(), JsTrap> {
        match tier {
            CapTier::WindowGlobal | CapTier::Primitive => {
                if matches!(name, "__proto__" | "prototype" | "constructor") {
                    Err(JsTrap::PrototypePollutionBlocked)
                } else {
                    Ok(())
                }
            }
            CapTier::PrimordialCore => {
                if let Some(oid) = obj.as_obj_id() {
                    self.guard_intrinsic_desc(oid, name, val, false)
                } else if matches!(name, "__proto__" | "prototype" | "constructor")
                    || crate::reg_intrinsics::normalize_builtin_method_name(name)
                        == "Symbol(Symbol.species)"
                {
                    Err(JsTrap::PrototypePollutionBlocked)
                } else {
                    Ok(())
                }
            }
            CapTier::HostCallable => {
                if matches!(name, "__proto__" | "constructor") {
                    Err(JsTrap::PrototypePollutionBlocked)
                } else {
                    Ok(())
                }
            }
            CapTier::WebIdlIface => self.guard_prop_write_webidl(obj, name, val),
            CapTier::Proxy => {
                if name == "__proto__" {
                    Err(JsTrap::PrototypePollutionBlocked)
                } else {
                    Ok(())
                }
            }
            CapTier::UserMutable => {
                if name == "__proto__" {
                    let allowed = match val {
                        Some(v) => {
                            obj.as_obj_id().is_some_and(|oid| self.is_null_proto_user_obj(oid))
                                || self.can_write_user_proto(obj, v)
                        }
                        None => self.can_write_user_proto_target(obj),
                    };
                    return if allowed {
                        Ok(())
                    } else {
                        Err(JsTrap::PrototypePollutionBlocked)
                    };
                }
                let can_set_ctor = name == "constructor"
                    && (obj.as_prom_id().is_some()
                        || obj.as_arr_id().is_some()
                        || obj.as_map_id().is_some()
                        || obj.as_set_id().is_some()
                        || obj.as_u8a_id().is_some());
                if matches!(name, "prototype" | "constructor")
                    && self.user_ctor_key(obj).is_none()
                    && obj.as_obj_id().is_none()
                    && !can_set_ctor
                {
                    return Err(JsTrap::PrototypePollutionBlocked);
                }
                Ok(())
            }
        }
    }

    fn guard_prop_write_webidl(
        &self,
        obj: JsWord,
        name: &str,
        val: Option<JsWord>,
    ) -> Result<(), JsTrap> {
        if let Some(oid) = obj.as_obj_id() {
            if name == "__proto__" {
                return Err(JsTrap::PrototypePollutionBlocked);
            }
            if name == "constructor"
                && !val.is_some_and(|v| self.user_ctor_key(v).is_some() || v.as_class_id().is_some())
            {
                return Err(JsTrap::PrototypePollutionBlocked);
            }
            if Self::is_tostringtag_key(name) {
                return if val.is_some_and(|v| self.is_plain_str_word(v)) {
                    Ok(())
                } else {
                    Err(JsTrap::PrototypePollutionBlocked)
                };
            }
            if let Some(v) = val {
                let derived = v.as_obj_id().is_some_and(|vid| {
                    self.objects.get(vid as usize).is_some_and(|vo| vo.proto == Some(oid))
                });
                if !self.is_callable_word(v) && !derived {
                    return Err(JsTrap::PrototypePollutionBlocked);
                }
            }
            return Ok(());
        }
        if obj.as_elem_id().is_some() {
            if name == "prototype" {
                return Err(JsTrap::PrototypePollutionBlocked);
            }
            if name == "__proto__" {
                return if val.is_some_and(|v| self.is_allowed_user_proto_target(v)) {
                    Ok(())
                } else {
                    Err(JsTrap::PrototypePollutionBlocked)
                };
            }
            if name == "constructor" {
                return if val.is_some_and(|v| {
                    self.user_ctor_key(v).is_some() || v.as_class_id().is_some()
                }) {
                    Ok(())
                } else {
                    Err(JsTrap::PrototypePollutionBlocked)
                };
            }
            return Ok(());
        }
        if matches!(name, "__proto__" | "prototype" | "constructor") {
            Err(JsTrap::PrototypePollutionBlocked)
        } else {
            Ok(())
        }
    }
}
