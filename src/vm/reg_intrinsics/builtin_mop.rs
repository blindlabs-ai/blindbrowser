//! SSOT for built-in constructor & namespace own-property MOP laws:
//! `Reflect.ownKeys`, `Object.getOwnPropertyNames`, `Object.getOwnPropertySymbols`,
//! `Object.getOwnPropertyDescriptors`, `Object.getOwnPropertyDescriptor`, and `Object.hasOwn`.

use crate::constants::webapi::REFLECT_METHODS;
use crate::html_dom::Document;
use crate::nanbox::{HostBuiltin, JsWord};
use crate::reg_intrinsics::normalize_builtin_method_name;
use crate::reg_mop::PropDescKind;
use crate::reg_vm::{is_catchable, BuiltInProtoKind, NativeFn, RegVm};
use crate::webapi::reg_webapi::webapi_u8a_ctor_prop;
use crate::zero_js_ast::JsTrap;

const OBJECT_STATICS: &[&str] = &[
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
    "groupBy",
];

const ARRAY_STATICS: &[&str] = &["isArray", "from", "of"];
const TYPED_ARRAY_STATICS: &[&str] = &["from", "of"];
const MAP_STATICS: &[&str] = &["groupBy"];

const PROMISE_STATICS: &[&str] = &[
    "resolve",
    "reject",
    "all",
    "allSettled",
    "any",
    "race",
    "withResolvers",
    "try",
];

const JSON_STATICS: &[&str] = &["parse", "stringify"];

const CONSOLE_STATICS: &[&str] = &[
    "log", "warn", "error", "info", "debug", "trace", "dir", "table", "time", "timeEnd",
    "group", "groupEnd", "assert", "clear",
];

const CRYPTO_STATICS: &[&str] = &["sha256", "getRandomValues", "randomUUID"];

const ZERO_STATICS: &[&str] = &["parseHtml", "stealthClear"];

const MATH_CONSTS: &[&str] = &[
    "PI", "E", "LN2", "LN10", "LOG2E", "LOG10E", "SQRT2", "SQRT1_2",
];

const MATH_METHODS: &[&str] = &[
    "abs", "floor", "ceil", "round", "sqrt", "min", "max", "sin", "cos", "tan", "asin", "acos",
    "atan", "atan2", "exp", "log", "log2", "log10", "trunc", "sign", "pow", "hypot", "imul",
    "clz32", "fround", "random",
];

const LOCATION_STATICS: &[&str] = &["toString", "assign", "replace", "reload"];

const NAVIGATOR_STATICS: &[&str] = &["sendBeacon", "vibrate", "javaEnabled"];

const DOCUMENT_STATICS: &[&str] = &[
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
    "appendChild",
    "removeChild",
    "insertBefore",
    "replaceChild",
    "contains",
    "hasChildNodes",
    "cloneNode",
    "getRootNode",
    "isSameNode",
    "isEqualNode",
    "hasFocus",
    "getSelection",
    "write",
    "writeln",
];

const WINDOW_STATICS: &[&str] = &[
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
];

const NUMBER_CONSTS: &[&str] = &[
    "NaN",
    "POSITIVE_INFINITY",
    "NEGATIVE_INFINITY",
    "MAX_SAFE_INTEGER",
    "MIN_SAFE_INTEGER",
    "MAX_VALUE",
    "MIN_VALUE",
    "EPSILON",
];

const NUMBER_METHODS: &[&str] = &[
    "isNaN",
    "isFinite",
    "isInteger",
    "isSafeInteger",
    "parseInt",
    "parseFloat",
];

const STRING_STATICS: &[&str] = &["fromCharCode", "fromCodePoint", "raw"];
const DATE_STATICS: &[&str] = &["now", "parse", "UTC"];
const BIGINT_STATICS: &[&str] = &["asUintN", "asIntN"];

pub(crate) const WELL_KNOWN_SYMBOL_NAMES: &[&str] = &[
    "iterator",
    "asyncIterator",
    "hasInstance",
    "isConcatSpreadable",
    "match",
    "matchAll",
    "replace",
    "search",
    "species",
    "split",
    "toPrimitive",
    "toStringTag",
    "unscopables",
    "dispose",
    "asyncDispose",
];

pub(crate) fn static_host_method_table(host: HostBuiltin) -> &'static [&'static str] {
    match host {
        HostBuiltin::Object => OBJECT_STATICS,
        HostBuiltin::Array => ARRAY_STATICS,
        HostBuiltin::Uint8ArrayCtor => TYPED_ARRAY_STATICS,
        HostBuiltin::MapCtor => MAP_STATICS,
        HostBuiltin::Promise => PROMISE_STATICS,
        HostBuiltin::Json => JSON_STATICS,
        HostBuiltin::Console => CONSOLE_STATICS,
        HostBuiltin::Crypto => CRYPTO_STATICS,
        HostBuiltin::Zero => ZERO_STATICS,
        HostBuiltin::Math => MATH_METHODS,
        HostBuiltin::Location => LOCATION_STATICS,
        HostBuiltin::Navigator => NAVIGATOR_STATICS,
        HostBuiltin::Document => DOCUMENT_STATICS,
        HostBuiltin::Window => WINDOW_STATICS,
        _ => &[],
    }
}

pub(crate) fn is_well_known_symbol_prop(name: &str) -> bool {
    WELL_KNOWN_SYMBOL_NAMES.contains(&name)
}

pub(crate) fn has_species_symbol(vm: &RegVm, target: JsWord) -> bool {
    matches!(
        target.as_host(),
        Some(
            HostBuiltin::Promise
                | HostBuiltin::Array
                | HostBuiltin::MapCtor
                | HostBuiltin::SetCtor
                | HostBuiltin::Uint8ArrayCtor
        )
    ) || target.as_nat_id().is_some_and(|nid| {
        matches!(vm.native_fns.get(nid as usize), Some(NativeFn::RegExpCtor))
    })
}

fn to_string_tag_value(vm: &RegVm, target: JsWord) -> Option<&'static str> {
    match target.as_host() {
        Some(HostBuiltin::Math) => return Some("Math"),
        Some(HostBuiltin::Json) => return Some("JSON"),
        _ => {}
    }
    if target
        .as_nat_id()
        .is_some_and(|nid| matches!(vm.native_fns.get(nid as usize), Some(NativeFn::ReflectObj)))
    {
        return Some("Reflect");
    }
    None
}

pub(crate) fn builtin_own_string_keys(vm: &RegVm, target: JsWord) -> Vec<&'static str> {
    let mut keys = Vec::new();
    if target.as_class_id().is_none() {
        if vm.fn_arity_length(target).is_some() {
            keys.push("length");
        }
        if vm.own_fn_has_name(target) {
            keys.push("name");
        }
        if vm.is_builtin_ctor_with_prototype(target) {
            keys.push("prototype");
        }
    }
    if let Some(host) = target.as_host() {
        match host {
            HostBuiltin::Math => {
                keys.extend_from_slice(MATH_CONSTS);
                keys.extend_from_slice(MATH_METHODS);
            }
            HostBuiltin::Uint8ArrayCtor => {
                keys.push("BYTES_PER_ELEMENT");
                keys.extend_from_slice(TYPED_ARRAY_STATICS);
            }
            HostBuiltin::Zero => {
                keys.push("version");
                keys.extend_from_slice(ZERO_STATICS);
            }
            HostBuiltin::Object
            | HostBuiltin::Array
            | HostBuiltin::Promise
            | HostBuiltin::MapCtor
            | HostBuiltin::Json
            | HostBuiltin::Console
            | HostBuiltin::Crypto => {
                keys.extend_from_slice(static_host_method_table(host));
            }
            _ => {}
        }
        return keys;
    }
    if let Some(nid) = target.as_nat_id() {
        match vm.native_fns.get(nid as usize) {
            Some(NativeFn::SymbolCtor) => {
                keys.push("for");
                keys.push("keyFor");
                keys.extend_from_slice(WELL_KNOWN_SYMBOL_NAMES);
            }
            Some(NativeFn::NumberCtor) => {
                keys.extend_from_slice(NUMBER_CONSTS);
                keys.extend_from_slice(NUMBER_METHODS);
            }
            Some(NativeFn::StringCtor) => keys.extend_from_slice(STRING_STATICS),
            Some(NativeFn::DateCtor) => keys.extend_from_slice(DATE_STATICS),
            Some(NativeFn::BigIntCtor) => keys.extend_from_slice(BIGINT_STATICS),
            Some(NativeFn::IteratorCtor) => keys.push("from"),
            Some(NativeFn::ProxyCtor) => keys.push("revocable"),
            Some(NativeFn::ReflectObj) => keys.extend_from_slice(REFLECT_METHODS),
            _ => {}
        }
    }
    keys
}

pub(crate) fn builtin_own_symbol_words(
    vm: &mut RegVm,
    target: JsWord,
) -> Result<Vec<JsWord>, JsTrap> {
    let mut syms = Vec::new();
    if has_species_symbol(vm, target) {
        if let Some(sw) = vm.get_symbol_static_prop("species")? {
            syms.push(sw);
        }
    }
    if to_string_tag_value(vm, target).is_some() {
        if let Some(sw) = vm.get_symbol_static_prop("toStringTag")? {
            syms.push(sw);
        }
    }
    Ok(syms)
}

pub(crate) fn builtin_has_own_prop(vm: &RegVm, target: JsWord, prop: &str) -> bool {
    let norm = normalize_builtin_method_name(prop);
    if norm == "Symbol(Symbol.species)" {
        return has_species_symbol(vm, target);
    }
    if norm == "Symbol(Symbol.toStringTag)" {
        return to_string_tag_value(vm, target).is_some();
    }
    builtin_own_string_keys(vm, target).contains(&prop)
}

pub(crate) fn builtin_own_prop_descriptor(
    vm: &mut RegVm,
    target: JsWord,
    prop: &str,
) -> Result<Option<JsWord>, JsTrap> {
    let norm = normalize_builtin_method_name(prop);
    if norm == "Symbol(Symbol.species)" && has_species_symbol(vm, target) {
        let getter = vm.alloc_native(NativeFn::ReturnThis)?;
        return Ok(Some(vm.build_prop_desc_word(
            PropDescKind::Accessor(getter, JsWord::UNDEFINED),
            false,
            true,
        )?));
    }
    if norm == "Symbol(Symbol.toStringTag)" {
        if let Some(tag) = to_string_tag_value(vm, target) {
            let tw = vm.alloc_str(tag.to_string());
            return Ok(Some(vm.build_prop_desc_word(
                PropDescKind::Data(tw, false),
                false,
                true,
            )?));
        }
    }
    if prop == "length" {
        if let Some(len) = vm.fn_arity_length(target) {
            return Ok(Some(vm.build_prop_desc_word(
                PropDescKind::Data(JsWord::from_int(len as i32), false),
                false,
                true,
            )?));
        }
    }
    if prop == "name" {
        if let Some(name_s) = vm.own_fn_name_str(target) {
            let nw = vm.alloc_str(name_s);
            return Ok(Some(vm.build_prop_desc_word(
                PropDescKind::Data(nw, false),
                false,
                true,
            )?));
        }
    }
    if prop == "prototype" && vm.is_builtin_ctor_with_prototype(target) {
        if let Some(pw) = vm.resolve_proto_prop_mut(target)? {
            return Ok(Some(vm.build_prop_desc_word(
                PropDescKind::Data(pw, false),
                false,
                false,
            )?));
        }
    }
    if let Some(host) = target.as_host() {
        if !builtin_own_string_keys(vm, target).contains(&prop) {
            return Ok(None);
        }
        if host == HostBuiltin::Uint8ArrayCtor && prop == "BYTES_PER_ELEMENT" {
            if let Some(v) = webapi_u8a_ctor_prop(prop) {
                return Ok(Some(vm.build_prop_desc_word(
                    PropDescKind::Data(v, false),
                    false,
                    false,
                )?));
            }
        }
        let sym = vm.syms.intern(prop);
        if let Some(val) = vm.get_host_builtin_prop(host, target, sym, prop, None)? {
            let is_const = host == HostBuiltin::Math && MATH_CONSTS.contains(&prop);
            return Ok(Some(vm.build_prop_desc_word(
                PropDescKind::Data(val, !is_const),
                false,
                !is_const,
            )?));
        }
        if let Some(m) = static_host_method_table(host).iter().find(|&&m| m == prop).copied() {
            let fn_w = vm.alloc_bound_tearoff(BuiltInProtoKind::Object, m, target)?;
            return Ok(Some(vm.build_prop_desc_word(
                PropDescKind::Data(fn_w, true),
                false,
                true,
            )?));
        }
        return Ok(None);
    }
    if let Some(nid) = target.as_nat_id() {
        if !builtin_own_string_keys(vm, target).contains(&prop) {
            return Ok(None);
        }
        if let Some(val) = vm.get_builtin_nat_static_prop(nid, prop)? {
            let is_sym_ctor = matches!(vm.native_fns.get(nid as usize), Some(NativeFn::SymbolCtor));
            let is_num_ctor = matches!(vm.native_fns.get(nid as usize), Some(NativeFn::NumberCtor));
            let is_const = (is_sym_ctor && is_well_known_symbol_prop(prop))
                || (is_num_ctor && NUMBER_CONSTS.contains(&prop));
            return Ok(Some(vm.build_prop_desc_word(
                PropDescKind::Data(val, !is_const),
                false,
                !is_const,
            )?));
        }
    }
    Ok(None)
}

pub(crate) fn append_builtin_own_descs(
    vm: &mut RegVm,
    target: JsWord,
    out: JsWord,
    seen: &mut std::collections::HashSet<String>,
) -> Result<(), JsTrap> {
    for k in builtin_own_string_keys(vm, target) {
        if seen.insert(k.to_string()) {
            if let Some(desc) = builtin_own_prop_descriptor(vm, target, k)? {
                vm.set_obj_prop_name(out, k, desc)?;
            }
        }
    }
    for sw in builtin_own_symbol_words(vm, target)? {
        let sk = vm.format_word(sw);
        if seen.insert(sk.clone()) {
            if let Some(desc) = builtin_own_prop_descriptor(vm, target, &sk)? {
                vm.set_obj_prop_name(out, &sk, desc)?;
            }
        }
    }
    Ok(())
}

pub(crate) fn promise_static_tearoff_name(method: &str) -> Option<&'static str> {
    match method {
        "resolve" => Some("__static_resolve"),
        "reject" => Some("__static_reject"),
        "withResolvers" => Some("__static_withResolvers"),
        "try" => Some("__static_try"),
        "all" => Some("__static_all"),
        "allSettled" => Some("__static_allSettled"),
        "any" => Some("__static_any"),
        "race" => Some("__static_race"),
        _ => None,
    }
}

fn new_promise_capability(
    vm: &mut RegVm,
    ctor: JsWord,
    doc: Option<&mut Document>,
) -> Result<(JsWord, JsWord, JsWord), JsTrap> {
    if !RegVm::is_non_prim(ctor) {
        return Err(JsTrap::TypeError(
            "Promise capability constructor is not an object".to_string(),
        ));
    }
    let cap_w = vm.alloc_obj(None)?;
    let cap_oid = cap_w.as_obj_id().ok_or(JsTrap::HeapLimitExceeded)?;
    let exec_fn = vm.alloc_native(NativeFn::PromCapExecutor(cap_oid))?;
    let prom = vm.new_call(ctor, &[exec_fn], doc)?;
    let res_fn = vm
        .get_obj_prop_by_name(cap_oid, "r")
        .unwrap_or(JsWord::UNDEFINED);
    let rej_fn = vm
        .get_obj_prop_by_name(cap_oid, "j")
        .unwrap_or(JsWord::UNDEFINED);
    if !vm.is_callable_word(res_fn) || !vm.is_callable_word(rej_fn) {
        return Err(JsTrap::TypeError(
            "Promise resolve or reject function is not callable".to_string(),
        ));
    }
    Ok((prom, res_fn, rej_fn))
}

pub(crate) fn eval_promise_static_method(
    vm: &mut RegVm,
    this_val: JsWord,
    method: &str,
    args: &[JsWord],
    mut doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    if !RegVm::is_non_prim(this_val) {
        return Err(JsTrap::TypeError(format!(
            "Promise.{method} called on non-object"
        )));
    }
    let is_builtin = this_val == JsWord::from_host(HostBuiltin::Promise);
    match method {
        "resolve" => {
            let x = args.first().copied().unwrap_or(JsWord::UNDEFINED);
            if x.as_prom_id().is_some() {
                let ctor = vm.get_prop_by_name_val(x, "constructor", doc.as_deref_mut())?;
                if ctor == this_val {
                    return Ok(x);
                }
            }
            if is_builtin {
                return vm.make_resolved_promise(x);
            }
            let (prom, res_fn, _) = new_promise_capability(vm, this_val, doc.as_deref_mut())?;
            vm.call_word(res_fn, JsWord::UNDEFINED, &[x], doc)?;
            Ok(prom)
        }
        "reject" => {
            let r = args.first().copied().unwrap_or(JsWord::UNDEFINED);
            if is_builtin {
                return vm.make_rejected_promise(r);
            }
            let (prom, _, rej_fn) = new_promise_capability(vm, this_val, doc.as_deref_mut())?;
            vm.call_word(rej_fn, JsWord::UNDEFINED, &[r], doc)?;
            Ok(prom)
        }
        "withResolvers" => {
            let (prom, res_fn, rej_fn) = new_promise_capability(vm, this_val, doc)?;
            let obj = vm.alloc_obj(None)?;
            vm.set_obj_prop_name(obj, "promise", prom)?;
            vm.set_obj_prop_name(obj, "resolve", res_fn)?;
            vm.set_obj_prop_name(obj, "reject", rej_fn)?;
            Ok(obj)
        }
        "try" => {
            if is_builtin {
                return crate::reg_intrinsics_std::call_host_method(
                    vm,
                    HostBuiltin::Promise,
                    "try",
                    args,
                    doc,
                );
            }
            let (prom, res_fn, rej_fn) = new_promise_capability(vm, this_val, doc.as_deref_mut())?;
            let cb = args.first().copied().unwrap_or(JsWord::UNDEFINED);
            if !vm.is_callable_word(cb) {
                let msg = vm.alloc_str("Promise.try callback is not a function".to_string());
                let err = vm.alloc_error_obj("TypeError", &[msg])?;
                vm.call_word(rej_fn, JsWord::UNDEFINED, &[err], doc)?;
                return Ok(prom);
            }
            let call_args = args.get(1..).unwrap_or(&[]);
            match vm.call_word(cb, JsWord::UNDEFINED, call_args, doc.as_deref_mut()) {
                Ok(v) => {
                    vm.call_word(res_fn, JsWord::UNDEFINED, &[v], doc)?;
                    Ok(prom)
                }
                Err(trap) if is_catchable(&trap) => {
                    let err_w = vm.trap_err_word(&trap);
                    vm.last_exc = JsWord::UNDEFINED;
                    vm.call_word(rej_fn, JsWord::UNDEFINED, &[err_w], doc)?;
                    Ok(prom)
                }
                Err(trap) => Err(trap),
            }
        }
        "all" | "allSettled" | "any" | "race" => {
            if is_builtin {
                return crate::reg_intrinsics_std::call_host_method(
                    vm,
                    HostBuiltin::Promise,
                    method,
                    args,
                    doc,
                );
            }
            let (prom, res_fn, rej_fn) = new_promise_capability(vm, this_val, doc.as_deref_mut())?;
            let inner = crate::reg_intrinsics_std::call_host_method(
                vm,
                HostBuiltin::Promise,
                method,
                args,
                doc.as_deref_mut(),
            )?;
            let _ = crate::reg_intrinsics::call_method_builtin(
                vm,
                inner,
                "then",
                &[res_fn, rej_fn],
                doc,
            )?;
            Ok(prom)
        }
        _ => crate::reg_intrinsics_std::call_host_method(
            vm,
            HostBuiltin::Promise,
            method,
            args,
            doc,
        ),
    }
}

pub(crate) fn webapi_class_static_own_prop(
    vm: &mut RegVm,
    cid: u32,
    prop: &str,
) -> Option<(JsWord, bool, bool, bool)> {
    if crate::reg_intrinsics::reg_webapi::is_singleton_class(vm, cid) {
        return None;
    }
    let val = crate::reg_intrinsics::reg_webapi::get_class_singleton_prop(vm, cid, prop)?;
    if prop == "BYTES_PER_ELEMENT" {
        return Some((val, false, false, false));
    }
    Some((val, true, true, true))
}
