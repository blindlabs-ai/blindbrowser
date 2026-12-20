//! Standard intrinsics for ZeroJS/ZeroTS V2: Array, String, Object statics,
//! per-origin storage (`reg_storage`), and core Web Platform APIs (`reg_webapi`).

pub use crate::webapi::{reg_storage, reg_webapi};

mod array_methods;
pub(crate) mod builtin_mop;
mod object_statics;
mod string_regex;
mod unicode_norm;

use array_methods::call_array_method;
pub(crate) use object_statics::copy_own_enumerable;
use object_statics::call_object_static;
use string_regex::call_string_method;
pub(crate) use string_regex::call_regexp_symbol_method;

use crate::constants::vm_sentinels::{
    KEY_ITER_DONE, KEY_ITER_IDX, KEY_ITER_ITEMS, PREFIX_SYM, SENTINEL_CHAR, SLOT_LEN_MASK,
    SLOT_TAG_MASK,
};
use crate::html_dom::Document;
use crate::nanbox::{HostBuiltin, JsWord, SymId};
use crate::reg_intrinsics_std::{
    call_host_fn_method, call_host_method, call_object_proto_method, call_std_obj_method,
    is_object_proto_method, new_std_ctor,
};
use crate::reg_vm::{NativeFn, RegVm};
use crate::zero_js_ast::JsTrap;

pub fn install_web_apis(vm: &mut RegVm) {
    reg_webapi::install_web_apis(vm);
}

pub fn set_non_obj_prop(
    vm: &mut RegVm,
    obj: JsWord,
    sym: SymId,
    val: JsWord,
    doc: Option<&mut Document>,
) -> Result<bool, JsTrap> {
    let name = vm.syms.resolve(sym).to_string();
    vm.check_prop_write_guard(obj, &name)?;
    if obj.as_host() == Some(HostBuiltin::Document) {
        if name == "cookie" {
            let raw = vm.format_word(val);
            reg_storage::set_document_cookie_str(vm, &raw, false)?;
            return Ok(true);
        }
        if name == "adoptedStyleSheets" {
            let sheets = reg_webapi::extract_adopted_sheet_texts(vm, val)?;
            let ksym = vm.syms.intern(reg_webapi::KEY_DOC_ADOPTED_SHEETS);
            vm.globals.insert(ksym, val);
            if let Some(d) = doc {
                d.set_doc_adopted_stylesheets(sheets);
            }
            return Ok(true);
        }
    }
    if let Some(pid) = obj.as_prom_id() {
        let k = SLOT_TAG_MASK | (pid & SLOT_LEN_MASK);
        let oid = match vm.fn_props.get(&k).copied() {
            Some(id) => id,
            None => {
                let ow = vm.alloc_obj(None)?;
                let id = ow.as_obj_id().ok_or(JsTrap::HeapLimitExceeded)?;
                vm.fn_props.insert(k, id);
                id
            }
        };
        vm.set_obj_prop_name(JsWord::from_obj_id(oid), &name, val)?;
        return Ok(true);
    }
    if let Some(cid) = obj.as_class_id() {
        let tag = vm.classes.get(cid as usize).map(|c| vm.syms.resolve(c.name).to_string());
        if let Some(tag_str) = tag {
            let is_storage = tag_str == reg_webapi::CLS_LOCAL_STORAGE
                || tag_str == reg_webapi::CLS_SESSION_STORAGE;
            if is_storage && name != "length" && !name.starts_with(SENTINEL_CHAR) {
                let is_local = tag_str == reg_webapi::CLS_LOCAL_STORAGE;
                let v = vm.format_word(val);
                reg_storage::storage_set_item(vm, is_local, &name, &v)?;
                return Ok(true);
            }
        }
    }
    Ok(false)
}

impl RegVm {
    pub fn install_web_apis(&mut self) {
        reg_webapi::install_web_apis(self);
    }

    pub fn set_document_cookie(&mut self, raw: &str) -> Result<(), JsTrap> {
        reg_storage::set_document_cookie_str(self, raw, false)
    }

    pub fn set_http_cookie(&mut self, raw: &str) -> Result<(), JsTrap> {
        reg_storage::set_document_cookie_str(self, raw, true)
    }

    pub fn get_document_cookie(&self) -> String {
        reg_storage::get_document_cookie_str(self)
    }

    pub fn set_stealth_mode(&mut self, enabled: bool) {
        reg_storage::set_stealth_mode_vm(self, enabled);
    }

    pub fn is_stealth_mode(&self) -> bool {
        reg_storage::is_stealth_mode_vm(self)
    }

    pub fn stealth_clear(&mut self) -> usize {
        reg_storage::stealth_clear_vm(self)
    }
}

pub(crate) fn new_builtin_ctor(
    vm: &mut RegVm,
    host: HostBuiltin,
    args: &[JsWord],
    doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    new_std_ctor(vm, host, args, doc)
}

pub(crate) fn normalize_builtin_method_name(name: &str) -> &str {
    if let Some(rest) = name.strip_prefix(PREFIX_SYM) {
        if let Some((_, desc)) = rest.split_once(':') {
            return match desc {
                "Symbol.iterator" => "Symbol(Symbol.iterator)",
                "Symbol.asyncIterator" => "Symbol(Symbol.asyncIterator)",
                "Symbol.toStringTag" => "Symbol(Symbol.toStringTag)",
                "Symbol.species" => "Symbol(Symbol.species)",
                "Symbol.unscopables" => "Symbol(Symbol.unscopables)",
                "Symbol.match" => "Symbol(Symbol.match)",
                "Symbol.matchAll" => "Symbol(Symbol.matchAll)",
                "Symbol.replace" => "Symbol(Symbol.replace)",
                "Symbol.search" => "Symbol(Symbol.search)",
                "Symbol.split" => "Symbol(Symbol.split)",
                "Symbol.toPrimitive" => "Symbol(Symbol.toPrimitive)",
                "Symbol.hasInstance" => "Symbol(Symbol.hasInstance)",
                "Symbol.isConcatSpreadable" => "Symbol(Symbol.isConcatSpreadable)",
                _ => name,
            };
        }
    }
    name
}

pub(crate) fn alloc_builtin_iter(vm: &mut RegVm, items: Vec<JsWord>) -> Result<JsWord, JsTrap> {
    let arr = vm.alloc_arr(items)?;
    let proto_oid = vm.resolve_iterator_proto_oid(0)?;
    let iter = vm.alloc_obj_with_proto(None, proto_oid, false, false)?;
    vm.set_obj_prop_name(iter, KEY_ITER_ITEMS, arr)?;
    vm.set_obj_prop_name(iter, KEY_ITER_IDX, JsWord::from_int(0))?;
    vm.set_obj_prop_name(iter, KEY_ITER_DONE, JsWord::FALSE)?;
    let next_fn = vm.alloc_native(NativeFn::IterNext)?;
    vm.set_obj_prop_name(iter, "next", next_fn)?;
    let self_fn = vm.alloc_native(NativeFn::ReturnThis)?;
    vm.set_obj_prop_name(iter, "Symbol(Symbol.iterator)", self_fn)?;
    if let Some(sym_w) = vm.get_symbol_static_prop("iterator")? {
        let key = vm.format_word(sym_w);
        vm.set_obj_prop_name(iter, &key, self_fn)?;
    }
    Ok(iter)
}

pub(crate) fn call_method_builtin(
    vm: &mut RegVm,
    recv: JsWord,
    name: &str,
    args: &[JsWord],
    doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    call_method_builtin_inner(vm, recv, name, args, doc, true)
}

pub(crate) fn call_method_builtin_native(
    vm: &mut RegVm,
    recv: JsWord,
    name: &str,
    args: &[JsWord],
    doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    call_method_builtin_inner(vm, recv, name, args, doc, false)
}

fn call_method_builtin_inner(
    vm: &mut RegVm,
    recv: JsWord,
    name: &str,
    args: &[JsWord],
    mut doc: Option<&mut Document>,
    allow_ce_webapi_override: bool,
) -> Result<JsWord, JsTrap> {
    let name = normalize_builtin_method_name(name);
    if let Some(aid) = recv.as_arr_id() { return call_array_method(vm, aid, name, args, doc); }
    if let Some(sid) = recv.as_str_id() { return call_string_method(vm, sid, name, args, doc); }
    if let Some(host) = recv.as_host() {
        if let Some(res) = call_host_fn_method(vm, host, name, args, doc.as_deref_mut())? {
            return Ok(res);
        }
        if host == HostBuiltin::Object {
            if name == "groupBy" {
                return crate::reg_intrinsics_std::group_by(
                    vm,
                    args.first().copied().unwrap_or(JsWord::UNDEFINED),
                    args.get(1).copied().unwrap_or(JsWord::UNDEFINED),
                    false,
                    doc,
                );
            }
            if is_object_proto_method(name) {
                return call_object_proto_method(vm, recv, name, args, doc);
            }
            return call_object_static(vm, name, args, doc);
        }
        return call_host_method(vm, host, name, args, doc);
    }
    if let Some(nid) = recv.as_nat_id() {
        match vm.native_fns.get(nid as usize) {
            Some(NativeFn::DateCtor) if name == "now" => {
                let ms = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map_or(0.0, |d| d.as_secs_f64() * 1000.0);
                return Ok(JsWord::from_num(ms));
            }
            Some(NativeFn::StringCtor) if name == "fromCharCode" => {
                let mut out = String::with_capacity(args.len());
                for &w in args {
                    let code = (vm.to_num(w) as u32) & 0xFFFF;
                    let ch = if (0xD800..=0xDFFF).contains(&code) {
                        crate::compiler::reg_lex::encode_lone_surrogate(code)
                    } else if let Some(c) = char::from_u32(code) {
                        c
                    } else {
                        continue;
                    };
                    out.push(ch);
                }
                return Ok(vm.alloc_str(out));
            }
            Some(NativeFn::StringCtor) if name == "raw" => {
                return vm.exec_proto_tearoff(
                    crate::reg_vm::BuiltInProtoKind::String,
                    "__static_raw",
                    recv,
                    args,
                    doc,
                );
            }
            Some(NativeFn::IteratorCtor) if name == "from" => {
                return crate::reg_intrinsics_std::iterator_from(
                    vm,
                    args.first().copied().unwrap_or(JsWord::UNDEFINED),
                    doc,
                );
            }
            Some(NativeFn::NumberCtor) => match name {
                "isNaN" => {
                    let res = args.first().and_then(|&w| w.as_f64()).is_some_and(f64::is_nan);
                    return Ok(JsWord::from_bool(res));
                }
                "isFinite" => {
                    let res = args.first().and_then(|&w| w.as_f64()).is_some_and(f64::is_finite);
                    return Ok(JsWord::from_bool(res));
                }
                "isInteger" => {
                    let res = args
                        .first()
                        .and_then(|&w| w.as_f64())
                        .is_some_and(|n| n.is_finite() && n.fract() == 0.0);
                    return Ok(JsWord::from_bool(res));
                }
                "isSafeInteger" => {
                    let res = args
                        .first()
                        .and_then(|&w| w.as_f64())
                        .is_some_and(|n| n.is_finite() && n.fract() == 0.0 && n.abs() <= 9_007_199_254_740_991.0);
                    return Ok(JsWord::from_bool(res));
                }
                _ => {}
            },
            _ => {}
        }
    }
    if allow_ce_webapi_override {
        call_std_obj_method(vm, recv, name, args, doc)
    } else {
        crate::reg_intrinsics_std::call_std_obj_method_native(vm, recv, name, args, doc)
    }
}


#[cfg(test)]
mod tests {
    use super::*;
    use crate::zero_js_dom::JsPolicy;

    #[test]
    fn string_search_and_signal2_set_prototype_of_laws() {
        let mut vm = RegVm::new(JsPolicy::default());
        let search_res = vm
            .eval_ts(
                r#"
                [
                    "hello world".search(/world/),
                    "hello world".search("wor"),
                    "abc123def".search(/\d+/),
                    "abc123def".search("\\d+"),
                    "hello".search(/xyz/),
                    "hello".search(),
                    "hello".search(undefined),
                    "AbC".search(/bc/i)
                ].join("|")
            "#,
            )
            .expect("string search");
        assert_eq!(vm.format_word(search_res), "6|6|3|3|-1|0|0|1");

        let proto_ok = vm
            .eval_ts(
                r#"
                const base = { greet: () => "hi", x: 41 };
                const child = { y: 1 };
                const ret = Object.setPrototypeOf(child, base);
                function Super() {}
                Super.prototype.fromSuper = () => "S";
                function Sub() {}
                Object.setPrototypeOf(Sub, Super);
                Object.setPrototypeOf(Sub.prototype, Super.prototype);
                const subInst = new Sub();
                const nulled = { a: 7 };
                Object.setPrototypeOf(nulled, null);
                const ro = {};
                Object.setPrototypeOf(ro, Error.prototype);
                [
                    ret === child,
                    child.greet(),
                    child.x + child.y,
                    Object.getPrototypeOf(child) === base,
                    Object.getPrototypeOf(Sub) === Super,
                    subInst.fromSuper(),
                    Object.getPrototypeOf(nulled) === null,
                    Object.getPrototypeOf(ro) === Error.prototype,
                    typeof ro.toString
                ].join("|")
            "#,
            )
            .expect("setPrototypeOf positive");
        assert_eq!(vm.format_word(proto_ok), "true|hi|42|true|true|S|true|true|function");

        for bad in [
            "Object.setPrototypeOf(Object.prototype, {});",
            "Object.setPrototypeOf(Object.prototype, null);",
            "Object.setPrototypeOf(Array.prototype, {});",
            "Object.setPrototypeOf(window, {});",
            "Object.setPrototypeOf(globalThis, {});",
            "Object.setPrototypeOf(Object, {});",
            "Object.setPrototypeOf(Array, {});",
            "const f = { a: 1 }; Object.freeze(f); Object.setPrototypeOf(f, { b: 2 });",
            "Object.setPrototypeOf({}, window);",
            "const r = {}; Object.setPrototypeOf(r, Error.prototype); Object.getPrototypeOf(r).pwn = 1;",
        ] {
            let err = vm.eval_ts(bad);
            assert_eq!(err, Err(JsTrap::PrototypePollutionBlocked), "must trap: {bad}");
        }

        assert!(matches!(
            vm.eval_ts("const c = {}; Object.setPrototypeOf(c, c);"),
            Err(JsTrap::TypeError(_))
        ));
        assert!(matches!(
            vm.eval_ts("Object.setPrototypeOf({}, 42);"),
            Err(JsTrap::TypeError(_))
        ));
    }
}
