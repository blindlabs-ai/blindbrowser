//! 220+ Case ES2022 Differential Oracle & Signal-2 K5-Security Partition.
//!
//! Default `cargo test` runs 100% offline and deterministic:
//! - Verified green ES2022 cases assert strict equality + counterfactual `assert_ne!`.
//! - Partitioned Signal-2 K5-Security cases assert fail-closed `PrototypePollutionBlocked` /
//!   `DynamicCodeForbidden` traps (never relaxed for V8 parity).
//! - Known open gaps (`known_red: true`) are diagnosed and reported cleanly; set
//!   `BLINDBROWSER_ORACLE_STRICT=1` to assert 0 open gaps, and `BLINDBROWSER_NODE_DIFF=1`
//!   to cross-check every pure-ES2022 expected output live against `node` (V8).

#![forbid(unsafe_code)]

use blindbrowser::{parse_html_sanitized, JsPolicy, JsTrap, JsWord, RegVm};
use std::io::Write;
use std::process::{Command, Stdio};

#[derive(Clone, Copy)]
struct DiffCase {
    id: &'static str,
    cat: &'static str,
    js: &'static str,
    expected: &'static str,
    sentinel: &'static str,
    doc_needed: bool,
    async_read: bool,
    known_red: bool,
}

#[derive(Clone, Copy)]
enum SecExpect {
    ProtoPollute,
    DynamicCode,
}

#[derive(Clone, Copy)]
struct SecCase {
    id: &'static str,
    js: &'static str,
    expect: SecExpect,
}

const fn ok(id: &'static str, cat: &'static str, js: &'static str, expected: &'static str, sentinel: &'static str) -> DiffCase {
    DiffCase { id, cat, js, expected, sentinel, doc_needed: false, async_read: false, known_red: false }
}

const fn ok_doc(id: &'static str, cat: &'static str, js: &'static str, expected: &'static str, sentinel: &'static str) -> DiffCase {
    DiffCase { id, cat, js, expected, sentinel, doc_needed: true, async_read: false, known_red: false }
}

const fn ok_async(id: &'static str, cat: &'static str, js: &'static str, expected: &'static str, sentinel: &'static str) -> DiffCase {
    DiffCase { id, cat, js, expected, sentinel, doc_needed: false, async_read: true, known_red: false }
}

const ES2022_CASES: &[DiffCase] = &[
    // =========================================================================
    // 1. Dynamic class extends Base mixin factories & class semantics (18 cases)
    // =========================================================================
    ok("CL01_mixin_distinct_static_is", "class_mixin",
        "function mix(B, tag) { return class extends B { static get is() { return tag; } tagName2() { return tag; } }; } class Base {} const A = mix(Base, 'yt-a'); const B2 = mix(Base, 'yt-b'); [A.is, B2.is, new A().tagName2(), new B2().tagName2()].join('|')",
        "yt-a|yt-b|yt-a|yt-b", "yt-b|yt-b|yt-b|yt-b"),
    ok("CL02_mixin_distinct_prototypes", "class_mixin",
        "function mix(B, v) { return class extends B { val() { return v; } }; } class Base {} const C1 = mix(Base, 1); const C2 = mix(Base, 2); [C1 === C2, C1.prototype === C2.prototype, new C1().val(), new C2().val()].join('|')",
        "false|false|1|2", "true|true|2|2"),
    ok("CL03_mixin_instanceof_isolation", "class_mixin",
        "function mix(B) { return class extends B {}; } class Base {} const M1 = mix(Base); const M2 = mix(Base); const a = new M1(); [a instanceof M1, a instanceof Base, a instanceof M2].join('|')",
        "true|true|false", "true|true|true"),
    ok("CL04_mixin_multi_chain_super", "class_mixin",
        "const M1 = (B) => class extends B { step() { return super.step() + '>M1'; } }; const M2 = (B) => class extends B { step() { return super.step() + '>M2'; } }; class Root { step() { return 'R'; } } class Leaf extends M2(M1(Root)) { step() { return super.step() + '>L'; } } new Leaf().step()",
        "R>M1>M2>L", "R>L"),
    ok_doc("CL05_mixin_extends_htmlelement_ce", "class_mixin",
        "function poly(B, tag) { return class extends B { static get is() { return tag; } kind() { return tag; } }; } const E1 = poly(HTMLElement, 'x-one'); const E2 = poly(HTMLElement, 'x-two'); customElements.define(E1.is, E1); customElements.define(E2.is, E2); const d1 = document.createElement('x-one'); const d2 = document.createElement('x-two'); [E1.is, E2.is, d1.kind(), d2.kind()].join('|')",
        "x-one|x-two|x-one|x-two", "x-two|x-two|x-two|x-two"),
    ok("CL06_basic_class_ctor_methods", "class_mixin",
        "class Pt { constructor(x, y) { this.x = x; this.y = y; } sum() { return this.x + this.y; } } new Pt(3, 4).sum()",
        "7", "0"),
    ok("CL07_class_extends_super_ctor", "class_mixin",
        "class A { constructor(n) { this.n = n; } f() { return this.n; } } class B extends A { constructor(n, m) { super(n); this.m = m; } f() { return super.f() + ':' + this.m; } } new B(5, 9).f()",
        "5:9", "0"),
    ok("CL08_class_static_methods_inherited", "class_mixin",
        "class A { static id() { return 'A'; } } class B extends A { static id2() { return super.id() + 'B'; } } [A.id(), B.id(), B.id2()].join('|')",
        "A|A|AB", "A||"),
    ok("CL09_class_instance_fields_init", "class_mixin",
        "class Box { x = 10; y = this.x + 5; } const b = new Box(); [b.x, b.y].join('|')",
        "10|15", "0|0"),
    ok("CL10_class_private_field_method", "class_mixin",
        "class Sec { #v = 41; #inc() { return this.#v + 1; } read() { return this.#inc(); } } new Sec().read()",
        "42", "0"),
    ok("CL11_class_getter_setter_proto", "class_mixin",
        "class C { constructor(v) { this._v = v; } get v() { return this._v * 2; } set v(x) { this._v = x + 1; } } const c = new C(3); const a = c.v; c.v = 10; [a, c.v].join('|')",
        "6|22", "0|0"),
    ok("CL12_class_computed_method_name", "class_mixin",
        "const k = 'dyn'; class C { [k](x) { return x + 7; } } new C().dyn(5)",
        "12", "0"),
    ok("CL13_class_expression_named", "class_mixin",
        "const X = class Inner { who() { return typeof Inner; } }; [new X().who(), typeof Inner].join('|')",
        "function|undefined", "undefined|undefined"),
    ok("CL14_class_static_field_block_or_val", "class_mixin",
        "class K { static tag = 'k1'; static n = 9; } [K.tag, K.n].join('|')",
        "k1|9", "|0"),
    ok("CL15_class_prototype_method_non_enum", "class_mixin",
        "class C { m() {} } [typeof C.prototype.m, Object.keys(C.prototype).length].join('|')",
        "function|0", "undefined|1"),
    ok("CL16_subclass_error_instanceof", "class_mixin",
        "class AppErr extends Error { constructor(m, c) { super(m); this.code = c; } } const e = new AppErr('bad', 422); [e instanceof AppErr, e instanceof Error, e.message, e.code].join('|')",
        "true|true|bad|422", "false|false||0"),
    ok("CL17_subclass_array_basic", "class_mixin",
        "class MyArr extends Array {} const a = new MyArr(1, 2, 3); [a instanceof MyArr, a instanceof Array, a.length, a[1]].join('|')",
        "true|true|3|2", "false|false|0|undefined"),
    ok("CL18_class_new_target", "class_mixin",
        "class Base { constructor() { this.nt = new.target === Base ? 'base' : 'sub'; } } class Sub extends Base {} [new Base().nt, new Sub().nt].join('|')",
        "base|sub", "base|base"),

    // =========================================================================
    // 2. Object-literal accessors, defineProperty merging, descriptors (22 cases)
    // =========================================================================
    ok("AC01_obj_lit_get_set_basic", "accessors_desc",
        "const o = { _x: 2, get x() { return this._x * 10; }, set x(v) { this._x = v + 1; } }; const a = o.x; o.x = 5; [a, o.x].join('|')",
        "20|60", "0|0"),
    ok("AC02_obj_lit_computed_get_set", "accessors_desc",
        "const k = 'val'; const o = { _v: 3, get [k]() { return this._v; }, set [k](n) { this._v = n * 2; } }; const a = o.val; o.val = 7; [a, o.val].join('|')",
        "3|14", "0|0"),
    ok("AC03_obj_lit_symbol_getter", "accessors_desc",
        "const s = Symbol('tag'); const o = { get [s]() { return 'ok'; } }; o[s]",
        "ok", "undefined"),
    ok("AC04_define_property_accessor_merge", "accessors_desc",
        "const o = { _a: 1 }; Object.defineProperty(o, 'a', { get() { return this._a; }, configurable: true }); Object.defineProperty(o, 'a', { set(v) { this._a = v + 10; } }); const x = o.a; o.a = 5; [x, o.a].join('|')",
        "1|15", "0|0"),
    ok("AC05_define_property_data_basic", "accessors_desc",
        "const o = {}; Object.defineProperty(o, 'k', { value: 99, writable: true, enumerable: true, configurable: true }); o.k",
        "99", "0"),
    ok("AC06_define_property_readonly_data", "accessors_desc",
        "const o = {}; Object.defineProperty(o, 'c', { value: 7, writable: false }); o.c = 99; o.c",
        "7", "99"),
    ok("AC07_get_own_prop_desc_obj_data", "accessors_desc",
        "const o = { a: 42 }; const d = Object.getOwnPropertyDescriptor(o, 'a'); [d.value, d.writable, d.enumerable, d.configurable].join('|')",
        "42|true|true|true", "undefined|false|false|false"),
    ok("AC08_get_own_prop_desc_obj_accessor", "accessors_desc",
        "const o = { get x() { return 1; } }; const d = Object.getOwnPropertyDescriptor(o, 'x'); [typeof d.get, typeof d.set, d.enumerable, d.configurable].join('|')",
        "function|undefined|true|true", "undefined|undefined|false|false"),
    ok("AC09_get_own_prop_desc_array", "accessors_desc",
        "const a = [10, 20]; const d0 = Object.getOwnPropertyDescriptor(a, '0'); const dl = Object.getOwnPropertyDescriptor(a, 'length'); [d0.value, d0.writable, dl.value, dl.enumerable].join('|')",
        "10|true|2|false", "undefined|false|0|true"),
    ok("AC10_get_own_prop_desc_string", "accessors_desc",
        "const s = 'hi'; const d0 = Object.getOwnPropertyDescriptor(s, '0'); const dl = Object.getOwnPropertyDescriptor(s, 'length'); [d0.value, d0.writable, dl.value, dl.configurable].join('|')",
        "h|false|2|false", "undefined|true|0|true"),
    ok("AC11_get_own_prop_desc_builtin_proto", "accessors_desc",
        "const d = Object.getOwnPropertyDescriptor(Array.prototype, 'map'); [typeof d.value, d.enumerable].join('|')",
        "function|false", "undefined|true"),
    ok_doc("AC12_get_own_prop_desc_elem", "accessors_desc",
        "const el = document.createElement('div'); Object.defineProperty(el, 'p', { get() { return 77; }, configurable: true }); const d = Object.getOwnPropertyDescriptor(el, 'p'); [el.p, typeof d.get].join('|')",
        "77|function", "undefined|undefined"),
    ok("AC13_get_own_prop_descriptors_obj", "accessors_desc",
        "const o = { a: 1, get b() { return 2; } }; const ds = Object.getOwnPropertyDescriptors(o); [ds.a.value, typeof ds.b.get].join('|')",
        "1|function", "undefined|undefined"),
    ok("AC14_define_properties_multi", "accessors_desc",
        "const o = {}; Object.defineProperties(o, { x: { value: 3, enumerable: true }, y: { get() { return this.x * 4; } } }); [o.x, o.y].join('|')",
        "3|12", "0|0"),
    ok("AC15_accessor_inherited_on_proto", "accessors_desc",
        "const p = { _v: 5, get v() { return this._v; }, set v(n) { this._v = n; } }; const c = Object.create(p); const a = c.v; c.v = 11; [a, c.v].join('|')",
        "5|11", "0|0"),
    ok("AC16_getter_this_binding_sub", "accessors_desc",
        "const p = { get doubled() { return this.n * 2; } }; const c = Object.create(p); c.n = 9; c.doubled",
        "18", "0"),
    ok("AC17_obj_shorthand_prop_method", "accessors_desc",
        "const a = 4, b = 5; const o = { a, b, sum() { return this.a + this.b; } }; o.sum()",
        "9", "0"),
    ok("AC18_obj_computed_data_prop", "accessors_desc",
        "const i = 2; const o = { ['k' + i]: 88 }; o.k2",
        "88", "undefined"),
    ok("AC19_define_property_missing_returns_undef", "accessors_desc",
        "String(Object.getOwnPropertyDescriptor({ a: 1 }, 'missing'))",
        "undefined", "null"),
    ok("AC20_define_property_on_fn", "accessors_desc",
        "function f() {} Object.defineProperty(f, 'meta', { value: 'ok' }); f.meta",
        "ok", "undefined"),
    ok("AC21_define_property_non_enumerable_hidden_in_keys", "accessors_desc",
        "const o = { a: 1 }; Object.defineProperty(o, 'hidden', { value: 2, enumerable: false }); Object.keys(o).join(',')",
        "a", "a,hidden"),
    ok("AC22_obj_proto_has_own_property_missing_inherited", "accessors_desc",
        "const p = { inh: 1 }; const o = Object.create(p); o.own = 2; [o.hasOwnProperty('own'), o.hasOwnProperty('inh')].join('|')",
        "true|false", "true|true"),

    // =========================================================================
    // 3. WeakMap/WeakSet/WeakRef/Map/Set/Iterators/for..of/Array.from (22 cases)
    // =========================================================================
    ok("CO01_weakmap_obj_and_frozen_keys", "collections",
        "const wm = new WeakMap(); const k1 = { a: 1 }; const k2 = Object.freeze({ b: 2 }); const k3 = Object.seal({ c: 3 }); wm.set(k1, 10).set(k2, 20).set(k3, 30); [wm.get(k1), wm.get(k2), wm.get(k3), wm.has(k2), wm.delete(k3), wm.has(k3)].join('|')",
        "10|20|30|true|true|false", "0|0|0|false|false|true"),
    ok("CO02_weakmap_arr_fn_class_keys", "collections",
        "const wm = new WeakMap(); const ka = [1]; const kf = function(){}; class K {} wm.set(ka, 'arr').set(kf, 'fn').set(K, 'cls'); [wm.get(ka), wm.get(kf), wm.get(K)].join('|')",
        "arr|fn|cls", "||"),
    ok_doc("CO03_weakmap_elem_key", "collections",
        "const wm = new WeakMap(); const el = document.createElement('div'); wm.set(el, 404); [wm.has(el), wm.get(el)].join('|')",
        "true|404", "false|undefined"),
    ok("CO04_weakset_frozen_sealed_keys", "collections",
        "const ws = new WeakSet(); const a = Object.freeze({}); const b = [1, 2]; ws.add(a).add(b); [ws.has(a), ws.has(b), ws.delete(a), ws.has(a)].join('|')",
        "true|true|true|false", "false|false|false|true"),
    ok("CO05_weakmap_rejects_primitive_key", "collections",
        "const wm = new WeakMap(); let ok = 'no'; try { wm.set(123, 1); } catch (e) { ok = 'err'; } ok",
        "err", "no"),
    ok("CO06_weakref_deref", "collections",
        "const target = { v: 55 }; const wr = new WeakRef(target); wr.deref().v",
        "55", "0"),
    ok("CO07_map_crud_and_size", "collections",
        "const m = new Map([['a', 1], ['b', 2]]); m.set('c', 3); m.set('a', 9); const d = m.delete('b'); [m.size, m.get('a'), m.has('b'), d].join('|')",
        "2|9|false|true", "0|0|true|false"),
    ok("CO08_map_same_value_zero_nan_neg0", "collections",
        "const m = new Map(); m.set(NaN, 'nan'); m.set(-0, 'zero'); [m.get(NaN), m.get(+0), m.size].join('|')",
        "nan|zero|2", "undefined|undefined|0"),
    ok("CO09_map_keys_values_entries_iter", "collections",
        "const m = new Map([['x', 1], ['y', 2]]); [Array.from(m.keys()).join(','), Array.from(m.values()).join(','), Array.from(m.entries(), p => p[0] + '=' + p[1]).join(',')].join('|')",
        "x,y|1,2|x=1,y=2", "||"),
    ok("CO10_map_for_of_destructure", "collections",
        "const m = new Map([['a', 2], ['b', 3]]); let s = 0; for (const [k, v] of m) { s += v; } s",
        "5", "0"),
    ok("CO11_map_forEach_args", "collections",
        "const m = new Map([['p', 4], ['q', 5]]); const out = []; m.forEach((v, k, mp) => out.push(k + ':' + v + ':' + (mp === m))); out.join(',')",
        "p:4:true,q:5:true", ""),
    ok("CO12_set_dedup_size_delete_clear", "collections",
        "const s = new Set([1, 2, 2, 3]); s.add(4); const d = s.delete(2); const sz1 = s.size; s.clear(); [sz1, d, s.size].join('|')",
        "3|true|0", "0|false|1"),
    ok("CO13_set_for_of_and_array_from", "collections",
        "const s = new Set(['a', 'b', 'c']); const a = []; for (const x of s) a.push(x); [a.join(','), Array.from(s, x => x.toUpperCase()).join(',')].join('|')",
        "a,b,c|A,B,C", "|"),
    ok("CO14_custom_symbol_iterator_for_of", "collections",
        "const rng = { [Symbol.iterator]() { let i = 1; return { next() { return i <= 3 ? { value: i++, done: false } : { done: true }; } }; } }; const a = []; for (const v of rng) a.push(v); a.join(',')",
        "1,2,3", ""),
    ok("CO15_array_from_custom_iterable_mapfn", "collections",
        "const it = { [Symbol.iterator]() { let i = 0; return { next() { return i < 3 ? { value: i++ + 10, done: false } : { done: true }; } }; } }; Array.from(it, (x, idx) => x + idx).join(',')",
        "10,12,14", ""),
    ok("CO16_array_from_array_like", "collections",
        "Array.from({ length: 3, 0: 'a', 1: 'b', 2: 'c' }).join(',')",
        "a,b,c", ""),
    ok("CO17_array_from_string_chars", "collections",
        "Array.from('abc').join('-')",
        "a-b-c", ""),
    ok("CO18_spread_set_into_array", "collections",
        "[...new Set([3, 1, 3, 2])].join(',')",
        "3,1,2", ""),
    ok("CO19_for_of_string", "collections",
        "let out = ''; for (const c of 'xyz') out += c + '.'; out",
        "x.y.z.", ""),
    ok("CO20_iterator_protocol_arr_entries", "collections",
        "const a = ['p', 'q']; const out = []; for (const [i, v] of a.entries()) out.push(i + ':' + v); out.join(',')",
        "0:p,1:q", ""),
    ok("CO21_weakmap_init_iterable", "collections",
        "const k = {}; const wm = new WeakMap([[k, 88]]); wm.get(k)",
        "88", "undefined"),
    ok("CO22_weakset_init_iterable", "collections",
        "const k = {}; const ws = new WeakSet([k]); ws.has(k)",
        "true", "false"),

    // =========================================================================
    // 4. Object.* statics (26 cases)
    // =========================================================================
    ok("OB01_object_keys_values_entries", "object_static",
        "const o = { a: 1, b: 2 }; [Object.keys(o).join(','), Object.values(o).join(','), Object.entries(o).map(e => e.join('=')).join(',')].join('|')",
        "a,b|1,2|a=1,b=2", "||"),
    ok("OB02_object_from_entries", "object_static",
        "const o = Object.fromEntries([['k1', 10], ['k2', 20]]); [o.k1, o.k2].join('|')",
        "10|20", "0|0"),
    ok("OB03_object_from_entries_map", "object_static",
        "const m = new Map([['x', 5], ['y', 6]]); const o = Object.fromEntries(m); [o.x, o.y].join('|')",
        "5|6", "undefined|undefined"),
    ok("OB04_object_assign_multi_src", "object_static",
        "const dst = { a: 1 }; const r = Object.assign(dst, { b: 2 }, { a: 3, c: 4 }); [r === dst, dst.a, dst.b, dst.c].join('|')",
        "true|3|2|4", "false|1|0|0"),
    ok("OB05_object_has_own", "object_static",
        "const p = { inh: 1 }; const o = Object.create(p); o.own = 2; [Object.hasOwn(o, 'own'), Object.hasOwn(o, 'inh')].join('|')",
        "true|false", "false|true"),
    ok("OB06_object_freeze_is_frozen", "object_static",
        "const o = Object.freeze({ a: 1 }); o.a = 99; o.b = 2; [Object.isFrozen(o), Object.isSealed(o), Object.isExtensible(o), o.a, String(o.b)].join('|')",
        "true|true|false|1|undefined", "false|false|true|99|2"),
    ok("OB07_object_seal_is_sealed", "object_static",
        "const o = Object.seal({ a: 1 }); o.a = 7; o.b = 2; delete o.a; [Object.isSealed(o), Object.isFrozen(o), Object.isExtensible(o), o.a, String(o.b)].join('|')",
        "true|false|false|7|undefined", "false|true|true|1|2"),
    ok("OB08_object_prevent_extensions", "object_static",
        "const o = Object.preventExtensions({ a: 1 }); o.a = 5; o.b = 2; [Object.isExtensible(o), o.a, String(o.b)].join('|')",
        "false|5|undefined", "true|1|2"),
    ok("OB09_object_create_null_proto", "object_static",
        "const o = Object.create(null); o.x = 12; [String(Object.getPrototypeOf(o)), o.x, 'toString' in o].join('|')",
        "null|12|false", "undefined|0|true"),
    ok("OB10_object_create_with_proto_and_props", "object_static",
        "const p = { g() { return this.x + 1; } }; const o = Object.create(p, { x: { value: 8, enumerable: true } }); [Object.getPrototypeOf(o) === p, o.g()].join('|')",
        "true|9", "false|0"),
    ok("OB11_object_set_prototype_of", "object_static",
        "const p = { k: 44 }; const o = {}; Object.setPrototypeOf(o, p); [Object.getPrototypeOf(o) === p, o.k].join('|')",
        "true|44", "false|undefined"),
    ok("OB12_object_is_nan_neg0", "object_static",
        "[Object.is(NaN, NaN), Object.is(+0, -0), Object.is(0, 0), Object.is('a', 'a')].join('|')",
        "true|false|true|true", "false|true|false|false"),
    ok("OB13_object_get_own_prop_names", "object_static",
        "const o = { a: 1 }; Object.defineProperty(o, 'b', { value: 2, enumerable: false }); Object.getOwnPropertyNames(o).sort().join(',')",
        "a,b", "a"),
    ok("OB14_object_get_own_prop_symbols", "object_static",
        "const s1 = Symbol('s1'); const o = { a: 1, [s1]: 2 }; const syms = Object.getOwnPropertySymbols(o); [syms.length, syms[0] === s1].join('|')",
        "1|true", "0|false"),
    ok("OB15_object_keys_excludes_symbols", "object_static",
        "const s = Symbol('k'); const o = { a: 1, [s]: 2 }; [Object.keys(o).join(','), o[s]].join('|')",
        "a|2", "a,@@sym|2"),
    ok("OB16_object_values_invokes_getter", "object_static",
        "const o = { a: 2, get b() { return this.a * 5; } }; Object.values(o).join(',')",
        "2,10", "2,undefined"),
    ok("OB17_object_assign_invokes_getter", "object_static",
        "const src = { get x() { return 33; } }; const dst = Object.assign({}, src); dst.x",
        "33", "undefined"),
    ok("OB18_object_spread_clone", "object_static",
        "const a = { x: 1, y: 2 }; const b = { ...a, y: 9, z: 3 }; [b.x, b.y, b.z].join('|')",
        "1|9|3", "1|2|undefined"),
    ok("OB19_object_delete_prop", "object_static",
        "const o = { a: 1, b: 2 }; const d = delete o.a; [d, 'a' in o, Object.keys(o).join(',')].join('|')",
        "true|false|b", "false|true|a,b"),
    ok("OB20_in_operator_inherited", "object_static",
        "const p = { x: 1 }; const o = Object.create(p); ['x' in o, Object.hasOwn(o, 'x')].join('|')",
        "true|false", "false|true"),
    ok("OB21_object_is_frozen_primitive", "object_static",
        "[Object.isFrozen(42), Object.isSealed('hi'), Object.isExtensible(true)].join('|')",
        "true|true|false", "false|false|true"),
    ok("OB22_object_is_frozen_primitive_check", "object_static",
        "Object.isFrozen(42)",
        "true", "false"),
    ok("OB23_object_get_proto_of_array", "object_static",
        "Object.getPrototypeOf([]) === Array.prototype",
        "true", "false"),
    ok("OB24_object_get_proto_of_fn", "object_static",
        "function f() {} Object.getPrototypeOf(f) === Function.prototype",
        "true", "false"),
    ok("OB25_object_freeze_nested_shallow", "object_static",
        "const o = Object.freeze({ inner: { x: 1 } }); o.inner.x = 2; o.inner.x",
        "2", "1"),
    ok("OB26_object_entries_empty", "object_static",
        "Object.entries({}).length",
        "0", "1"),

    // =========================================================================
    // 5. DataView & TypedArrays (24 cases)
    // =========================================================================
    ok("TA01_dataview_basic_u16_be_le", "typedarray_dataview",
        "const buf = new ArrayBuffer(8); const dv = new DataView(buf); dv.setUint16(0, 0x1234, false); dv.setUint16(2, 0x1234, true); [dv.getUint16(0, false), dv.getUint16(0, true), dv.getUint16(2, true), dv.getUint8(0), dv.getUint8(1)].join('|')",
        "4660|13330|4660|18|52", "0|0|0|0|0"),
    ok("TA02_dataview_i8_u8_i16_i32_u32", "typedarray_dataview",
        "const dv = new DataView(new ArrayBuffer(12)); dv.setInt8(0, -5); dv.setUint8(1, 250); dv.setInt16(2, -1234, true); dv.setInt32(4, -100000, false); dv.setUint32(8, 0x80000001, true); [dv.getInt8(0), dv.getUint8(1), dv.getInt16(2, true), dv.getInt32(4, false), dv.getUint32(8, true)].join('|')",
        "-5|250|-1234|-100000|2147483649", "0|0|0|0|0"),
    ok("TA03_dataview_f32_f64_endian", "typedarray_dataview",
        "const dv = new DataView(new ArrayBuffer(12)); dv.setFloat32(0, 1.5, true); dv.setFloat64(4, 3.25, false); [dv.getFloat32(0, true), dv.getFloat64(4, false)].join('|')",
        "1.5|3.25", "0|0"),
    ok("TA04_dataview_shared_buffer_offset_len", "typedarray_dataview",
        "const u8 = new Uint8Array([0, 0, 0x01, 0x02, 0x03, 0x04]); const dv = new DataView(u8.buffer, 2, 4); [dv.byteOffset, dv.byteLength, dv.buffer === u8.buffer, dv.getUint16(0, false), dv.getUint16(2, true)].join('|')",
        "2|4|true|258|1027", "0|0|false|0|0"),
    ok("TA05_dataview_mutation_visible_in_u8", "typedarray_dataview",
        "const u8 = new Uint8Array(6); const dv = new DataView(u8.buffer, 1, 4); dv.setUint32(0, 0x0A0B0C0D, false); [u8[1], u8[2], u8[3], u8[4]].join('|')",
        "10|11|12|13", "0|0|0|0"),
    ok("TA06_dataview_oob_throws_range_error", "typedarray_dataview",
        "const dv = new DataView(new ArrayBuffer(4)); let err = 'none'; try { dv.getUint32(1); } catch (e) { err = e instanceof RangeError ? 'range' : 'other'; } err",
        "range", "none"),
    ok("TA07_u8a_buffer_byteoffset_bytelen", "typedarray_dataview",
        "const u8 = new Uint8Array([10, 20, 30, 40]); const sub = u8.subarray(1, 3); [u8.BYTES_PER_ELEMENT, u8.byteOffset, u8.byteLength, sub.byteOffset, sub.byteLength, sub[0], sub[1]].join('|')",
        "1|0|4|1|2|20|30", "0|0|0|0|0|0|0"),
    ok("TA08_subarray_shares_backing_store", "typedarray_dataview",
        "const a = new Uint8Array([1, 2, 3, 4]); const s = a.subarray(1, 3); s[0] = 99; [a[1], s.length].join('|')",
        "99|2", "2|2"),
    ok("TA09_u8a_slice_copies", "typedarray_dataview",
        "const a = new Uint8Array([1, 2, 3, 4]); const s = a.slice(1, 3); s[0] = 99; [a[1], s[0]].join('|')",
        "2|99", "99|99"),
    ok("TA10_u8a_set_and_ops", "typedarray_dataview",
        "const a = new Uint8Array(5); a.set([7, 8, 9], 1); [a.join(','), a.indexOf(8), a.includes(9)].join('|')",
        "0,7,8,9,0|2|true", "|0|false"),
    ok("TA11_i8a_wrap_and_bounds", "typedarray_dataview",
        "const a = new Int8Array([127, 128, -1, -129]); [a[0], a[1], a[2], a[3], a.length].join('|')",
        "127|-128|-1|127|4", "0|0|0|0|0"),
    ok("TA12_u8ca_clamping", "typedarray_dataview",
        "const a = new Uint8ClampedArray([-10, 0, 128, 300]); [a[0], a[1], a[2], a[3]].join('|')",
        "0|0|128|255", "-10|0|128|300"),
    ok("TA13_i16a_u16a", "typedarray_dataview",
        "const i = new Int16Array([-1, 32768]); const u = new Uint16Array([-1, 65535]); [i[0], i[1], u[0], u[1]].join('|')",
        "-1|-32768|65535|65535", "0|0|0|0"),
    ok("TA14_i32a_u32a", "typedarray_dataview",
        "const i = new Int32Array([-1, 2147483648]); const u = new Uint32Array([-1, 4294967295]); [i[0], i[1], u[0], u[1]].join('|')",
        "-1|-2147483648|4294967295|4294967295", "0|0|0|0"),
    ok("TA15_f32a_f64a", "typedarray_dataview",
        "const f32 = new Float32Array([1.5, -2.25]); const f64 = new Float64Array([3.125, -4.5]); [f32[0], f32[1], f64[0], f64[1]].join('|')",
        "1.5|-2.25|3.125|-4.5", "0|0|0|0"),
    ok("TA16_typed_array_bytes_per_elem_and_bytelength", "typedarray_dataview",
        "const f32 = new Float32Array(3); const i32 = new Int32Array(2); const i16 = new Int16Array(4); [f32.BYTES_PER_ELEMENT, f32.byteLength, i32.byteLength, i16.byteLength].join('|')",
        "4|12|8|8", "0|0|0|0"),
    ok("TA17_array_buffer_is_view", "typedarray_dataview",
        "[ArrayBuffer.isView(new Uint8Array(2)), ArrayBuffer.isView(new Int32Array(1)), ArrayBuffer.isView([]), ArrayBuffer.isView(new ArrayBuffer(2))].join('|')",
        "true|true|false|false", "false|false|true|true"),
    ok("TA18_array_buffer_is_view_dataview", "typedarray_dataview",
        "ArrayBuffer.isView(new DataView(new ArrayBuffer(4)))",
        "true", "false"),
    ok("TA19_u16a_over_shared_arraybuffer_with_offset", "typedarray_dataview",
        "const buf = new ArrayBuffer(8); const u8 = new Uint8Array(buf); u8[2] = 0x34; u8[3] = 0x12; const u16 = new Uint16Array(buf, 2, 2); [u16.length, u16.byteOffset, u16.byteLength, u16[0]].join('|')",
        "2|2|4|4660", "0|0|0|0"),
    ok("TA20_u8a_map_filter_reduce", "typedarray_dataview",
        "const a = new Uint8Array([1, 2, 3, 4]); const m = a.map(x => x * 2); const f = a.filter(x => x > 2); const s = a.reduce((p, c) => p + c, 0); [m.join(','), f.join(','), s].join('|')",
        "2,4,6,8|3,4|10", "||0"),
    ok("TA21_u8a_fill", "typedarray_dataview",
        "const a = new Uint8Array(4); a.fill(9, 1, 3); a.join(',')",
        "0,9,9,0", "0,0,0,0"),
    ok("TA22_array_buffer_slice", "typedarray_dataview",
        "const ab = new ArrayBuffer(4); const u = new Uint8Array(ab); u[1] = 42; const s = ab.slice(1, 3); [s.byteLength, new Uint8Array(s)[0]].join('|')",
        "2|42", "0|0"),
    ok("TA23_bigint64array_basic", "typedarray_dataview",
        "const b = new BigInt64Array([1n, -2n]); [b.length, b.byteLength, String(b[0]), String(b[1])].join('|')",
        "2|16|1|-2", "0|0||"),
    ok("TA24_dataview_bigint64", "typedarray_dataview",
        "const dv = new DataView(new ArrayBuffer(8)); dv.setBigInt64(0, -1234567890123n, true); String(dv.getBigInt64(0, true))",
        "-1234567890123", "0"),

    // =========================================================================
    // 6. Proxy & Reflect (20 cases)
    // =========================================================================
    ok("PR01_proxy_get_set_traps", "proxy_reflect",
        "const t = { a: 1 }; const p = new Proxy(t, { get(o, k) { return k in o ? o[k] * 10 : -1; }, set(o, k, v) { o[k] = v + 1; return true; } }); p.b = 4; [p.a, p.b, p.missing, t.b].join('|')",
        "10|50|-1|5", "0|0|0|0"),
    ok("PR02_proxy_has_and_delete", "proxy_reflect",
        "const t = { _s: 1, pub: 2 }; const p = new Proxy(t, { has(o, k) { return k[0] !== '_' && k in o; }, deleteProperty(o, k) { if (k[0] === '_') return false; delete o[k]; return true; } }); ['_s' in p, 'pub' in p, delete p._s, delete p.pub, 'pub' in t].join('|')",
        "false|true|false|true|false", "true|false|true|false|true"),
    ok("PR03_proxy_apply_trap", "proxy_reflect",
        "const fn = (a, b) => a + b; const p = new Proxy(fn, { apply(target, thisArg, args) { return target(args[0], args[1]) * 2; } }); p(3, 4)",
        "14", "7"),
    ok("PR04_proxy_construct_trap", "proxy_reflect",
        "class Box { constructor(x) { this.x = x; } } const P = new Proxy(Box, { construct(Target, args) { return new Target(args[0] + 100); } }); new P(5).x",
        "105", "5"),
    ok("PR05_proxy_own_keys", "proxy_reflect",
        "const p = new Proxy({ a: 1, _b: 2, c: 3 }, { ownKeys(o) { return Object.keys(o).filter(k => !k.startsWith('_')); } }); Object.keys(p).join(',')",
        "a,c", "a,_b,c"),
    ok("PR06_proxy_get_set_prototype_of", "proxy_reflect",
        "const proto = { tag: 'p' }; const p = new Proxy({}, { getPrototypeOf() { return proto; } }); Object.getPrototypeOf(p) === proto",
        "true", "false"),
    ok("PR07_proxy_define_and_get_own_prop_desc", "proxy_reflect",
        "let trapped = false; const t = {}; const p = new Proxy(t, { defineProperty(o, k, d) { trapped = true; return Reflect.defineProperty(o, k, d); } }); Object.defineProperty(p, 'x', { value: 11, enumerable: true }); [trapped, t.x].join('|')",
        "true|11", "false|undefined"),
    ok("PR08_proxy_revocable", "proxy_reflect",
        "const r = Proxy.revocable({ x: 7 }, {}); const before = r.proxy.x; r.revoke(); let after = 'ok'; try { const _ = r.proxy.x; } catch (e) { after = 'revoked'; } [before, after].join('|')",
        "7|revoked", "7|ok"),
    ok("PR09_reflect_get_set_receiver", "proxy_reflect",
        "const t = { _v: 1, get v() { return this._v; }, set v(n) { this._v = n; } }; const recv = { _v: 99 }; const g = Reflect.get(t, 'v', recv); Reflect.set(t, 'v', 42, recv); [g, t._v, recv._v].join('|')",
        "99|1|42", "1|42|99"),
    ok("PR10_reflect_has_delete", "proxy_reflect",
        "const o = { a: 1, b: 2 }; [Reflect.has(o, 'a'), Reflect.deleteProperty(o, 'a'), Reflect.has(o, 'a')].join('|')",
        "true|true|false", "false|false|true"),
    ok("PR11_reflect_apply", "proxy_reflect",
        "function add(a, b) { return this.base + a + b; } Reflect.apply(add, { base: 10 }, [2, 3])",
        "15", "0"),
    ok("PR12_reflect_construct", "proxy_reflect",
        "class Pair { constructor(a, b) { this.s = a + ':' + b; } } const x = Reflect.construct(Pair, ['hello', 'world']); [x instanceof Pair, x.s].join('|')",
        "true|hello:world", "false|"),
    ok("PR13_reflect_own_keys", "proxy_reflect",
        "const o = { x: 1, y: 2 }; Reflect.ownKeys(o).join(',')",
        "x,y", ""),
    ok("PR14_reflect_get_set_proto", "proxy_reflect",
        "const p = { k: 5 }; const o = {}; [Reflect.setPrototypeOf(o, p), Reflect.getPrototypeOf(o) === p, o.k].join('|')",
        "true|true|5", "false|false|undefined"),
    ok("PR15_reflect_define_prop_frozen_false", "proxy_reflect",
        "const o = Object.freeze({ a: 1 }); [Reflect.defineProperty(o, 'b', { value: 2 }), Reflect.set(o, 'a', 9), o.a].join('|')",
        "false|false|1", "true|true|9"),
    ok("PR16_reflect_extensible_prevent", "proxy_reflect",
        "const o = { a: 1 }; [Reflect.isExtensible(o), Reflect.preventExtensions(o), Reflect.isExtensible(o)].join('|')",
        "true|true|false", "false|false|true"),
    ok("PR17_reflect_get_own_prop_desc", "proxy_reflect",
        "const d = Reflect.getOwnPropertyDescriptor({ x: 3 }, 'x'); [d.value, d.writable].join('|')",
        "3|true", "undefined|false"),
    ok("PR18_proxy_nested_get", "proxy_reflect",
        "const p1 = new Proxy({ a: 2 }, { get(o, k) { return o[k] + 1; } }); const p2 = new Proxy(p1, { get(o, k) { return o[k] * 3; } }); p2.a",
        "9", "2"),
    ok("PR19_proxy_is_extensible_trap", "proxy_reflect",
        "const p = new Proxy({}, { isExtensible() { return true; } }); Reflect.isExtensible(p)",
        "true", "false"),
    ok("PR20_reflect_own_keys_includes_symbols", "proxy_reflect",
        "const s = Symbol('z'); const o = { a: 1, [s]: 2 }; Reflect.ownKeys(o).length",
        "2", "1"),

    // =========================================================================
    // 7. Symbol.* (14 cases)
    // =========================================================================
    ok("SY01_symbol_uniqueness_and_typeof", "symbol",
        "const a = Symbol('x'); const b = Symbol('x'); [typeof a, a === b, a.description, a.toString()].join('|')",
        "symbol|false|x|Symbol(x)", "string|true||"),
    ok("SY02_symbol_for_and_key_for", "symbol",
        "const g1 = Symbol.for('app.k'); const g2 = Symbol.for('app.k'); const l = Symbol('app.k'); [g1 === g2, Symbol.keyFor(g1), String(Symbol.keyFor(l))].join('|')",
        "true|app.k|undefined", "false||"),
    ok("SY03_symbol_object_key_and_bracket", "symbol",
        "const s = Symbol('secret'); const o = { [s]: 77 }; o[s]",
        "77", "undefined"),
    ok("SY04_symbol_well_known_exist", "symbol",
        "[typeof Symbol.iterator, typeof Symbol.asyncIterator, typeof Symbol.toStringTag, typeof Symbol.toPrimitive, typeof Symbol.hasInstance, typeof Symbol.species, typeof Symbol.match, typeof Symbol.replace, typeof Symbol.search, typeof Symbol.split].every(t => t === 'symbol')",
        "true", "false"),
    ok("SY05_symbol_iterator_dot_vs_bracket", "symbol",
        "Symbol.iterator === Symbol['iterator']",
        "true", "false"),
    ok("SY06_symbol_to_string_tag_on_object", "symbol",
        "const o = { [Symbol.toStringTag]: 'CustomTag' }; Object.prototype.toString.call(o)",
        "[object CustomTag]", "[object Object]"),
    ok("SY07_symbol_to_primitive_hint", "symbol",
        "const o = { [Symbol.toPrimitive](hint) { return hint === 'number' ? 42 : 'str'; } }; [Number(o), String(o), o + 1].join('|')",
        "42|str|str1", "NaN|[object Object]|[object Object]1"),
    ok("SY08_symbol_has_instance", "symbol",
        "class Even { static [Symbol.hasInstance](x) { return typeof x === 'number' && x % 2 === 0; } } [4 instanceof Even, 5 instanceof Even].join('|')",
        "true|false", "false|false"),
    ok("SY09_symbol_new_throws", "symbol",
        "let r = 'no'; try { new Symbol('x'); } catch (e) { r = 'err'; } r",
        "err", "no"),
    ok("SY10_symbol_key_not_in_for_in", "symbol",
        "const s = Symbol('h'); const o = { a: 1, [s]: 2 }; const ks = []; for (const k in o) ks.push(k); ks.join(',')",
        "a", "a,@@sym"),
    ok("SY11_symbol_json_stringify_omits", "symbol",
        "const s = Symbol('k'); JSON.stringify({ a: 1, [s]: 2 })",
        "{\"a\":1}", "{}"),
    ok("SY12_symbol_prototype_exists", "symbol",
        "typeof Symbol.prototype",
        "object", "undefined"),
    ok("SY13_symbol_no_desc", "symbol",
        "const s = Symbol(); [String(s.description), s.toString()].join('|')",
        "undefined|Symbol()", "|"),
    ok("SY14_symbol_well_known_descriptions", "symbol",
        "[Symbol.iterator.description, Symbol.toStringTag.description].join('|')",
        "Symbol.iterator|Symbol.toStringTag", "|"),

    // =========================================================================
    // 8. Promise & Async/Await (16 cases)
    // =========================================================================
    ok_async("PM01_promise_resolve_then", "promise_async",
        "var __r = ''; Promise.resolve(21).then(v => v * 2).then(v => { __r = String(v); });",
        "42", ""),
    ok_async("PM02_promise_reject_catch_finally", "promise_async",
        "var __r = ''; Promise.reject('boom').catch(e => 'caught:' + e).finally(() => { __r += '|fin'; }).then(v => { __r = v + __r; });",
        "caught:boom|fin", ""),
    ok_async("PM03_promise_ctor_resolve", "promise_async",
        "var __r = ''; new Promise(res => res(99)).then(v => { __r = String(v); });",
        "99", ""),
    ok_async("PM04_promise_ctor_throw_rejects", "promise_async",
        "var __r = ''; new Promise(() => { throw new Error('x'); }).catch(e => { __r = e.message; });",
        "x", ""),
    ok_async("PM05_promise_all_values", "promise_async",
        "var __r = ''; Promise.all([Promise.resolve(1), 2, Promise.resolve(3)]).then(a => { __r = a.join(','); });",
        "1,2,3", ""),
    ok_async("PM06_promise_all_rejects_fast", "promise_async",
        "var __r = ''; Promise.all([Promise.resolve(1), Promise.reject('fail')]).catch(e => { __r = String(e); });",
        "fail", ""),
    ok_async("PM07_promise_all_settled", "promise_async",
        "var __r = ''; Promise.allSettled([Promise.resolve(1), Promise.reject('no')]).then(a => { __r = a.map(x => x.status + ':' + (x.status === 'fulfilled' ? x.value : x.reason)).join('|'); });",
        "fulfilled:1|rejected:no", ""),
    ok_async("PM08_promise_race_first", "promise_async",
        "var __r = ''; Promise.race([Promise.resolve('first'), new Promise(() => {})]).then(v => { __r = String(v); });",
        "first", ""),
    ok_async("PM09_promise_any_first_fulfilled", "promise_async",
        "var __r = ''; Promise.any([Promise.reject('a'), Promise.resolve('win'), Promise.reject('b')]).then(v => { __r = String(v); });",
        "win", ""),
    ok_async("PM10_promise_with_resolvers", "promise_async",
        "var __r = ''; const { promise, resolve } = Promise.withResolvers(); promise.then(v => { __r = String(v); }); resolve('ok');",
        "ok", ""),
    ok_async("PM11_async_await_basic", "promise_async",
        "var __r = ''; async function f() { const a = await Promise.resolve(10); const b = await 5; return a + b; } f().then(v => { __r = String(v); });",
        "15", ""),
    ok_async("PM12_async_try_catch_await_reject", "promise_async",
        "var __r = ''; async function f() { try { await Promise.reject('err42'); return 'bad'; } catch (e) { return 'ok:' + e; } } f().then(v => { __r = v; });",
        "ok:err42", ""),
    ok_async("PM13_queue_microtask_order", "promise_async",
        "var __r = ''; const log = []; log.push('1'); queueMicrotask(() => { log.push('2'); __r = log.join(','); }); log.push('3');",
        "1,3,2", "1,2,3"),
    ok_async("PM14_then_throws_propagates_to_catch", "promise_async",
        "var __r = ''; Promise.resolve(1).then(() => { throw 'oops'; }).then(() => 'skip').catch(e => { __r = String(e); });",
        "oops", ""),
    ok_async("PM15_finally_preserves_resolved_value", "promise_async",
        "var __r = ''; Promise.resolve(77).finally(() => 999).then(v => { __r = String(v); });",
        "77", "999"),
    ok_async("PM16_promise_all_pending_resolves_in_order", "promise_async",
        "var __r = ''; let r1, r2; const p1 = new Promise(r => { r1 = r; }); const p2 = new Promise(r => { r2 = r; }); Promise.all([p1, p2]).then(a => { __r = a.join(','); }); r2('B'); r1('A');",
        "A,B", "B,A"),

    // =========================================================================
    // 9. BigInt (12 cases)
    // =========================================================================
    ok("BI01_bigint_literal_and_typeof", "bigint",
        "const b = 9007199254740993n; [typeof b, String(b)].join('|')",
        "bigint|9007199254740993", "number|0"),
    ok("BI02_bigint_arithmetic", "bigint",
        "[(10n + 20n), (30n - 7n), (6n * 7n), (23n / 5n), (23n % 5n), (2n ** 10n)].map(String).join('|')",
        "30|23|42|4|3|1024", "0|0|0|0|0|0"),
    ok("BI03_bigint_bitwise", "bigint",
        "[(0b1010n & 0b1100n), (0b1010n | 0b0101n), (0b1010n ^ 0b1111n), (1n << 40n), (1024n >> 3n)].map(String).join('|')",
        "8|15|5|1099511627776|128", "0|0|0|0|0"),
    ok("BI04_bigint_comparisons", "bigint",
        "[10n === 10n, 10n == 10, 10n === 10, 10n < 20n, 10n < 20, 10n > 5].join('|')",
        "true|true|false|true|true|true", "false|false|true|false|false|false"),
    ok("BI05_bigint_ctor_from_str_num", "bigint",
        "[BigInt('12345678901234567890'), BigInt(42)].map(String).join('|')",
        "12345678901234567890|42", "0|0"),
    ok("BI06_bigint_to_string_radix", "bigint",
        "[(255n).toString(16), (42n).toString(2), (-15n).toString(10)].join('|')",
        "ff|101010|-15", "||"),
    ok("BI07_bigint_mixed_plus_throws", "bigint",
        "let r = 'no'; try { const _ = 1n + 2; } catch (e) { r = 'typeerr'; } r",
        "typeerr", "no"),
    ok("BI08_bigint_unary_neg_and_not", "bigint",
        "[String(-5n), !0n, !1n, Boolean(0n), Boolean(1n)].join('|')",
        "-5|true|false|false|true", "0|false|true|true|false"),
    ok("BI09_bigint_div_zero_throws", "bigint",
        "let r = 'no'; try { const _ = 1n / 0n; } catch (e) { r = 'range'; } r",
        "range", "no"),
    ok("BI10_bigint_large_mul", "bigint",
        "String(1000000000000n * 1000000000000n)",
        "1000000000000000000000000", "0"),
    ok("BI11_bigint_object_key_stringified", "bigint",
        "const o = {}; o[12n] = 'dozen'; o['12']",
        "dozen", "undefined"),
    ok("BI12_bigint_map_key_distinct_from_num", "bigint",
        "const m = new Map([[1n, 'bi'], [1, 'num']]); [m.get(1n), m.get(1), m.size].join('|')",
        "bi|num|2", "||0"),

    // =========================================================================
    // 10. RegExp flags, groups, methods (14 cases)
    // =========================================================================
    ok("RE01_regexp_literal_test_exec", "regexp",
        "const re = /([a-z]+)-(\\d+)/; const m = re.exec('id: foo-42!'); [re.test('bar-9'), m[0], m[1], m[2]].join('|')",
        "true|foo-42|foo|42", "false|||"),
    ok("RE02_regexp_case_insensitive", "regexp",
        "[/hello/i.test('HeLLo'), /hello/.test('HeLLo')].join('|')",
        "true|false", "false|true"),
    ok("RE03_regexp_global_match", "regexp",
        "'a1 b22 c333'.match(/\\d+/g).join(',')",
        "1,22,333", ""),
    ok("RE04_regexp_multiline_anchors", "regexp",
        "'foo\\nbar\\nbaz'.match(/^b\\w+/gm).join(',')",
        "bar,baz", ""),
    ok("RE05_regexp_dotall_s_flag", "regexp",
        "[/a.b/s.test('a\\nb'), /a.b/.test('a\\nb')].join('|')",
        "true|false", "false|true"),
    ok("RE06_regexp_ctor_dynamic", "regexp",
        "const re = new RegExp('ab+c', 'i'); [re.test('ABBBC'), re.source, re.flags].join('|')",
        "true|ab+c|i", "false||"),
    ok("RE07_regexp_replace_capture_groups", "regexp",
        "'2026-11-30'.replace(/(\\d{4})-(\\d{2})-(\\d{2})/, '$2/$3/$1')",
        "11/30/2026", ""),
    ok("RE08_regexp_replace_fn_groups", "regexp",
        "'a1 b2'.replace(/([a-z])(\\d)/g, (_, l, d) => l.toUpperCase() + (Number(d) * 2))",
        "A2 B4", ""),
    ok("RE09_regexp_string_search", "regexp",
        "['hello 42 world'.search(/\\d+/), 'abc'.search(/\\d+/)].join('|')",
        "6|-1", "-1|0"),
    ok("RE10_regexp_alternation_and_quantifiers", "regexp",
        "[/^(cat|dog)+$/.test('catdogcat'), /^(cat|dog)+$/.test('catbird')].join('|')",
        "true|false", "false|true"),
    ok("RE11_regexp_named_capture_groups", "regexp",
        "const m = '2026-11'.match(/(?<y>\\d{4})-(?<m>\\d{2})/); [m.groups.y, m.groups.m].join('|')",
        "2026|11", "|"),
    ok("RE12_regexp_sticky_y_last_index", "regexp",
        "const re = /\\d+/y; re.lastIndex = 2; const m = re.exec('ab12cd'); [m ? m[0] : 'none', re.lastIndex].join('|')",
        "12|4", "none|0"),
    ok("RE13_regexp_split_by_regex", "regexp",
        "'a, b; c'.split(/[,;]\\s*/).join('|')",
        "a|b|c", "a, b; c"),
    ok("RE14_regexp_word_boundary", "regexp",
        "[/\\bcat\\b/.test('a cat sat'), /\\bcat\\b/.test('scatter')].join('|')",
        "true|false", "false|true"),

    // =========================================================================
    // 11. Array / String ES2022 methods (26 cases)
    // =========================================================================
    ok("AS01_arr_at_pos_neg_oob", "array_string",
        "const a = [10, 20, 30]; [a.at(0), a.at(-1), a.at(-3), String(a.at(5))].join('|')",
        "10|30|10|undefined", "0|0|0|0"),
    ok("AS02_arr_flat_depths", "array_string",
        "const a = [1, [2, [3, [4]]]]; [JSON.stringify(a.flat()), JSON.stringify(a.flat(2))].join('|')",
        "[1,2,[3,[4]]]|[1,2,3,[4]]", "[]|[]"),
    ok("AS03_arr_flat_map", "array_string",
        "[1, 2, 3].flatMap(x => [x, x * 10]).join(',')",
        "1,10,2,20,3,30", ""),
    ok("AS04_arr_find_last_and_index", "array_string",
        "const a = [5, 12, 8, 130, 44]; [a.findLast(x => x > 10), a.findLastIndex(x => x > 10)].join('|')",
        "44|4", "12|1"),
    ok("AS05_arr_to_sorted_immutable", "array_string",
        "const a = [3, 1, 2]; const b = a.toSorted((x, y) => x - y); [a.join(','), b.join(',')].join('|')",
        "3,1,2|1,2,3", "1,2,3|1,2,3"),
    ok("AS06_arr_to_reversed_to_spliced_with", "array_string",
        "const a = [1, 2, 3]; [a.toReversed().join(','), a.toSpliced(1, 1, 9, 8).join(','), a.with(1, 99).join(','), a.join(',')].join('|')",
        "3,2,1|1,9,8,3|1,99,3|1,2,3", "|||"),
    ok("AS07_arr_reduce_right", "array_string",
        "['a', 'b', 'c'].reduceRight((acc, v) => acc + v, '')",
        "cba", "abc"),
    ok("AS08_arr_find_find_index_some_every", "array_string",
        "const a = [2, 4, 6, 7]; [a.find(x => x % 2 === 1), a.findIndex(x => x % 2 === 1), a.some(x => x > 6), a.every(x => x % 2 === 0)].join('|')",
        "7|3|true|false", "0|0|false|true"),
    ok("AS09_arr_slice_splice_concat", "array_string",
        "const a = [1, 2, 3, 4]; const rem = a.splice(1, 2, 9); [rem.join(','), a.join(','), a.slice(-2).join(','), a.concat([5, 6]).join(',')].join('|')",
        "2,3|1,9,4|9,4|1,9,4,5,6", "|||"),
    ok("AS10_arr_sort_numeric_and_lex", "array_string",
        "const a = [10, 2, 1]; const s1 = a.slice().sort().join(','); const s2 = a.slice().sort((x, y) => x - y).join(','); [s1, s2].join('|')",
        "1,10,2|1,2,10", "|"),
    ok("AS11_arr_includes_last_index_of", "array_string",
        "const a = [1, 2, 3, 2, 1]; [a.includes(3), a.includes(9), a.indexOf(2), a.lastIndexOf(2)].join('|')",
        "true|false|1|3", "false|true|0|0"),
    ok("AS12_arr_fill_copy_within", "array_string",
        "const a = [1, 2, 3, 4, 5]; a.copyWithin(0, 3); const b = [0, 0, 0]; b.fill(7, 1, 3); [a.join(','), b.join(',')].join('|')",
        "4,5,3,4,5|0,7,7", "|"),
    ok("AS13_arr_is_array_and_of", "array_string",
        "[Array.isArray([]), Array.isArray({ length: 0 }), Array.of(1, 2, 3).join(',')].join('|')",
        "true|false|1,2,3", "false|true|"),
    ok("AS14_str_replace_all_str_and_regex", "array_string",
        "['a-b-c'.replaceAll('-', '_'), 'a1b2'.replaceAll(/\\d/g, 'X')].join('|')",
        "a_b_c|aXbX", "|"),
    ok("AS15_str_match_all", "array_string",
        "const ms = Array.from('x1 y22'.matchAll(/([a-z])(\\d+)/g), m => m[1] + '=' + m[2]); ms.join(',')",
        "x=1,y=22", ""),
    ok("AS16_str_at_pos_neg", "array_string",
        "const s = 'abcd'; [s.at(0), s.at(-1), String(s.at(9))].join('|')",
        "a|d|undefined", "||"),
    ok("AS17_str_pad_start_pad_end", "array_string",
        "['5'.padStart(3, '0'), 'hi'.padEnd(5, '.')].join('|')",
        "005|hi...", "5|hi"),
    ok("AS18_str_trim_start_end", "array_string",
        "['  hi  '.trim(), '  hi  '.trimStart(), '  hi  '.trimEnd()].map(s => '[' + s + ']').join('|')",
        "[hi]|[hi  ]|[  hi]", "||"),
    ok("AS19_str_starts_ends_includes", "array_string",
        "const s = 'hello world'; [s.startsWith('hel'), s.endsWith('rld'), s.includes('lo w')].join('|')",
        "true|true|true", "false|false|false"),
    ok("AS20_str_slice_substring_substr", "array_string",
        "const s = 'abcdef'; [s.slice(1, -1), s.substring(4, 1), s.substr(2, 3)].join('|')",
        "bcde|bcd|cde", "||"),
    ok("AS21_str_char_code_point_from_char_code", "array_string",
        "['A'.charCodeAt(0), 'A'.codePointAt(0), String.fromCharCode(65, 66, 67)].join('|')",
        "65|65|ABC", "0|0|"),
    ok("AS22_str_repeat_concat_locale_cmp", "array_string",
        "['ab'.repeat(3), 'x'.concat('y', 'z'), 'a'.localeCompare('b') < 0].join('|')",
        "ababab|xyz|true", "||false"),
    ok("AS23_str_split_empty_and_sep", "array_string",
        "['abc'.split('').join(','), 'a::b::c'.split('::').join(',')].join('|')",
        "a,b,c|a,b,c", "|"),
    ok("AS24_str_index_last_index", "array_string",
        "const s = 'ababa'; [s.indexOf('ba'), s.lastIndexOf('ba'), s.indexOf('z')].join('|')",
        "1|3|-1", "0|0|0"),
    ok("AS25_str_from_code_point", "array_string",
        "String.fromCodePoint(65, 90)",
        "AZ", ""),
    ok("AS26_arr_keys_values_iter_spread", "array_string",
        "const a = ['x', 'y']; [[...a.keys()].join(','), [...a.values()].join(',')].join('|')",
        "0,1|x,y", "|"),

    // =========================================================================
    // 12. Destructuring, defaults, rest/spread, ?., ??, try/catch/finally, closures (24 cases)
    // =========================================================================
    ok("SYX01_array_destructuring_rest_default", "syntax_closures",
        "const [a, b = 10, ...rest] = [1, undefined, 3, 4]; [a, b, rest.join(',')].join('|')",
        "1|10|3,4", "0|0|"),
    ok("SYX02_object_destructuring_rename_default_nested", "syntax_closures",
        "const { a: x, b = 9, nested: { c } } = { a: 2, nested: { c: 5 } }; [x, b, c].join('|')",
        "2|9|5", "0|0|0"),
    ok("SYX03_fn_default_params_and_rest", "syntax_closures",
        "function f(a, b = a * 2, ...r) { return [a, b, r.length].join(':'); } [f(3), f(3, 1, 8, 9)].join('|')",
        "3:6:0|3:1:2", "|"),
    ok("SYX04_spread_in_call_and_array", "syntax_closures",
        "function sum(a, b, c) { return a + b + c; } const p = [2, 3]; [sum(1, ...p), [0, ...p, 4].join(',')].join('|')",
        "6|0,2,3,4", "0|"),
    ok("SYX05_optional_chaining_prop_call_idx", "syntax_closures",
        "const o = { a: { fn: x => x + 1 }, arr: [7] }; const n = null; [o?.a?.fn?.(4), o?.arr?.[0], n?.a?.b, n?.fn?.()].map(String).join('|')",
        "5|7|undefined|undefined", "0|0|null|null"),
    ok("SYX06_nullish_coalescing_vs_or", "syntax_closures",
        "[0 ?? 9, '' ?? 'x', false ?? true, null ?? 'n', undefined ?? 'u', 0 || 9].join('|')",
        "0||false|n|u|9", "9|x|true|||0"),
    ok("SYX07_logical_assignment_ops", "syntax_closures",
        "let a = 0, b = null, c = 5; a ||= 3; b ??= 8; c &&= 12; [a, b, c].join('|')",
        "3|8|12", "0|null|5"),
    ok("SYX08_try_catch_finally_stale_exc_clear", "syntax_closures",
        "let t = ''; try { throw 'e1'; } catch (e) { t += e; } finally { t += '|fin'; } let after = 'ok'; try { after = 'clean'; } catch (e2) { after = 'stale:' + e2; } [t, after].join('|')",
        "e1|fin|clean", "|stale"),
    ok("SYX09_try_finally_without_catch_preserves_throw", "syntax_closures",
        "let fin = false; let caught = ''; try { try { throw 'boom'; } finally { fin = true; } } catch (e) { caught = e; } [fin, caught].join('|')",
        "true|boom", "false|"),
    ok("SYX10_closure_lexical_this_arrow", "syntax_closures",
        "const obj = { v: 10, make() { return (x) => this.v + x; } }; const fn = obj.make(); fn(5)",
        "15", "0"),
    ok("SYX11_closure_block_let_loop_capture", "syntax_closures",
        "const fns = []; for (let i = 0; i < 4; i++) { fns.push(() => i); } fns.map(f => f()).join(',')",
        "0,1,2,3", "4,4,4,4"),
    ok("SYX12_template_literal_expr_nested", "syntax_closures",
        "const x = 6, y = 7; `${x}*${y}=${x * y}`",
        "6*7=42", ""),
    ok("SYX13_tagged_template_literal", "syntax_closures",
        "function tag(strs, ...vals) { return strs.join('|') + '::' + vals.join(','); } const a = 1, b = 2; tag`x${a}y${b}z`",
        "x|y|z::1,2", ""),
    ok("SYX14_switch_fallthrough_and_default", "syntax_closures",
        "function f(k) { let s = ''; switch (k) { case 1: s += 'a'; case 2: s += 'b'; break; default: s += 'd'; } return s; } [f(1), f(2), f(9)].join('|')",
        "ab|b|d", "||"),
    ok("SYX15_labeled_break_continue", "syntax_closures",
        "let c = 0; outer: for (let i = 0; i < 4; i++) { for (let j = 0; j < 4; j++) { if (j === 2) continue outer; if (i === 2 && j === 1) break outer; c++; } } c",
        "5", "0"),
    ok("SYX16_short_circuit_and_or", "syntax_closures",
        "let side = 0; const r1 = false && (side = 1); const r2 = true || (side = 2); [r1, r2, side].join('|')",
        "false|true|0", "true|false|2"),
    ok("SYX17_for_in_prototype_chain", "syntax_closures",
        "const p = { a: 1 }; const o = Object.create(p); o.b = 2; const ks = []; for (const k in o) ks.push(k); ks.sort().join(',')",
        "a,b", "b"),
    ok("SYX18_json_parse_stringify_roundtrip", "syntax_closures",
        "const v = JSON.parse('{\"a\":1,\"b\":[true,null,\"hi\"]}'); JSON.stringify(v)",
        "{\"a\":1,\"b\":[true,null,\"hi\"]}", "{}"),
    ok("SYX19_number_static_checks_and_constants", "syntax_closures",
        "[Number.isInteger(4.0), Number.isInteger(4.5), Number.isSafeInteger(9007199254740991), Number.isSafeInteger(9007199254740992), Number.isNaN('NaN'), Number.isFinite(42)].join('|')",
        "true|false|true|false|false|true", "false|true|false|true|true|false"),
    ok("SYX20_number_proto_to_fixed_radix", "syntax_closures",
        "[(3.14159).toFixed(2), (255).toString(16)].join('|')",
        "3.14|ff", "3|255"),
    ok("SYX21_math_methods_and_constants", "syntax_closures",
        "[Math.floor(-1.2), Math.ceil(-1.2), Math.trunc(-1.9), Math.sign(-5), Math.imul(0xffffffff, 5), Math.clz32(1)].join('|')",
        "-2|-1|-1|-1|-5|31", "0|0|0|0|0|0"),
    ok("SYX22_date_utc_iso_getters", "syntax_closures",
        "const d = new Date(0); [d.getTime(), d.toISOString(), d.getUTCFullYear(), d.getUTCMonth(), d.getUTCDate()].join('|')",
        "0|1970-01-01T00:00:00.000Z|1970|0|1", "1||0|0|0"),
    ok("SYX23_encode_decode_uri_component", "syntax_closures",
        "const enc = encodeURIComponent('a b&c=1'); [enc, decodeURIComponent(enc)].join('|')",
        "a%20b%26c%3D1|a b&c=1", "|"),
    ok("SYX24_typeof_all_primitives_and_obj", "syntax_closures",
        "[typeof undefined, typeof null, typeof true, typeof 1, typeof 'a', typeof 1n, typeof Symbol(), typeof {}, typeof (() => {})].join('|')",
        "undefined|object|boolean|number|string|bigint|symbol|object|function", "||||||||"),

    // =========================================================================
    // 13. WebIDL Core & DOM Prototype Checks (10 extra cases -> total 230 cases!)
    // =========================================================================
    ok("WI01_url_and_search_params", "webidl",
        "const u = new URL('https://example.com:8080/p?a=1&b=2#h'); [u.protocol, u.hostname, u.port, u.pathname, u.searchParams.get('a'), u.hash].join('|')",
        "https:|example.com|8080|/p|1|#h", "|||||"),
    ok("WI02_text_encoder_decoder", "webidl",
        "const enc = new TextEncoder().encode('hello'); const dec = new TextDecoder().decode(enc); [enc.length, enc[0], dec].join('|')",
        "5|104|hello", "0|0|"),
    ok("WI03_abort_controller_signal", "webidl",
        "const ac = new AbortController(); let fired = false; ac.signal.addEventListener('abort', () => { fired = true; }); ac.abort('stop'); [ac.signal.aborted, ac.signal.reason, fired].join('|')",
        "true|stop|true", "false||false"),
    ok("WI04_headers_case_insensitive", "webidl",
        "const h = new Headers([['Content-Type', 'text/plain']]); [h.has('content-type'), h.get('CONTENT-TYPE')].join('|')",
        "true|text/plain", "false|"),
    ok("WI05_event_and_custom_event", "webidl",
        "const ev = new CustomEvent('ping', { detail: { n: 42 }, bubbles: true, cancelable: true }); ev.preventDefault(); [ev.type, ev.detail.n, ev.bubbles, ev.defaultPrevented].join('|')",
        "ping|42|true|true", "|0|false|false"),
    ok_doc("WI06_dom_classlist_dataset_attrs", "webidl",
        "const el = document.createElement('div'); el.setAttribute('data-user-id', 'u7'); el.classList.add('a', 'b'); [el.dataset.userId, el.classList.contains('b'), el.getAttribute('class')].join('|')",
        "u7|true|a b", "|false|"),
    ok_doc("WI07_dom_shadow_root_slot", "webidl",
        "const host = document.createElement('div'); const sr = host.attachShadow({ mode: 'open' }); const sp = document.createElement('span'); sp.textContent = 'hi'; sr.appendChild(sp); [host.shadowRoot === sr, sr.querySelector('span').textContent].join('|')",
        "true|hi", "false|"),
    ok("WI08_message_channel_types", "webidl",
        "const mc = new MessageChannel(); [mc instanceof MessageChannel, mc.port1 instanceof MessagePort, mc.port2 instanceof EventTarget].join('|')",
        "true|true|true", "false|false|false"),
    ok("WI09_trusted_types_policy", "webidl",
        "const p = window.trustedTypes.createPolicy('p', { createHTML: s => s }); const h = p.createHTML('<b>1</b>'); [window.trustedTypes.isHTML(h), String(h)].join('|')",
        "true|<b>1</b>", "false|"),
    ok("WI10_blob_and_formdata_basic", "webidl",
        "const b = new Blob(['abc'], { type: 'text/plain' }); const fd = new FormData(); fd.append('k', 'v'); [b.size, b.type, fd.get('k')].join('|')",
        "3|text/plain|v", "0||"),

    // =========================================================================
    // 14. Strict Mode `this`, Reflect Allowlist & Host Polyfills (10 cases -> 258!)
    // =========================================================================
    ok("SM01_strict_unbound_this_undefined", "strict_mode",
        "(function(){ 'use strict'; return (function(){ return this === undefined; })(); })()",
        "true", "false"),
    ok("SM02_sloppy_unbound_this_globalthis", "strict_mode",
        "(function(){ return this === globalThis; })()",
        "true", "false"),
    ok("SM03_script_strict_nested_fn_this_undefined", "strict_mode",
        "'use strict'; function f() { return function g() { return this === undefined; }(); } const arr = () => this === globalThis; [this === globalThis, f(), arr()].join('|')",
        "true|true|true", "true|false|false"),
    ok("SM04_class_method_detached_this_undefined", "strict_mode",
        "class C { m() { return this === undefined; } } const D = class { n() { return function() { return this === undefined; }(); } }; [(0, C.prototype.m)(), (0, D.prototype.n)()].join('|')",
        "true|true", "false|false"),
    ok("SM05_strict_call_spread_and_explicit_null", "strict_mode",
        "function sl() { return this === globalThis; } function st() { 'use strict'; return this === null; } function stU() { 'use strict'; return this === undefined; } const a = [1]; [sl(...a), stU(...a), st.call(null), sl.call(null)].join('|')",
        "true|true|true|true", "false|false|false|false"),
    ok("RF01_reflect_allowlist_and_unknown_undef", "proxy_reflect",
        "[typeof Reflect, typeof Reflect.get, typeof Reflect.metadata, typeof Reflect.call, typeof Reflect.hasOwnProperty].join('|')",
        "object|function|undefined|undefined|function", "object|function|function|function|function"),
    ok("RF02_reflect_unknown_call_throws_not_a_function", "proxy_reflect",
        "let msg = ''; try { Reflect.metadata({}); } catch (e) { msg = String(e.message || e); } [!msg.includes('called on non-object'), msg.length > 0].join('|')",
        "true|true", "false|true"),
    ok("RF03_reflect_metadata_polyfill_commutes", "proxy_reflect",
        "Reflect.metadata = (a, b) => a + ':' + b; const direct = Reflect.metadata('x', 'y'); const detached = (0, Reflect.metadata)('x', 'y'); [typeof Reflect.metadata, direct === detached, direct].join('|')",
        "function|true|x:y", "undefined|false|"),
    ok("HM01_object_polyfill_commutes", "host_polyfill",
        "Object.poly = (a, b) => a + b; const direct = Object.poly(2, 3); const detached = (0, Object.poly)(2, 3); [typeof Object.poly, direct === detached, direct].join('|')",
        "function|true|5", "undefined|false|"),
    ok("HM02_math_polyfill_commutes", "host_polyfill",
        "Math.poly = (a, b) => a + b; const direct = Math.poly(2, 3); const detached = (0, Math.poly)(2, 3); [typeof Math.poly, direct === detached, direct].join('|')",
        "function|true|5", "undefined|false|"),

    // =========================================================================
    // 15. ES2022 Lexer, Nested Templates, Regex-vs-Division & Escapes (10 cases)
    // =========================================================================
    ok("LX01_nested_tpl_depth4", "lexer_tpl",
        "const n = 5; `${`a:${`${`b:${n + 1}`}`}`}`",
        "a:b:6", ""),
    ok("LX02_tpl_regex_with_braces_after_return", "lexer_tpl",
        concat!(
            "`${(() => { return /a{1,2}/.test('aa'); })()}|",
            "${(() => { if (true) return /}/.test('}'); })()}`",
        ),
        "true|true", "false|false"),
    ok("LX03_tpl_postfix_incdec_div_before_tpl", "lexer_tpl",
        "let x = 10; let y = 20; `${x++ / 2}` + '|' + `${y-- / 4}` + '|' + x + '|' + y",
        "5|5|11|19", "0|0|10|20"),
    ok("LX04_tpl_trailing_dot_num_div_before_tpl", "lexer_tpl",
        "`${1. / 2}` + '|' + `${3. / 2}`",
        "0.5|1.5", "0|0"),
    ok("LX05_tpl_obj_literal_braces_and_methods", "lexer_tpl",
        "`${({ a: 7, m() { return '{}'; } }).a}|${({ k: 9 }).k}|${({ a: 1 }) / 2}`",
        "7|9|NaN", "0|0|0"),
    ok("LX06_tpl_escaped_backticks_and_dollar_brace", "lexer_tpl",
        "`\\`ok\\`:\\${x}:${/`ok`/.test('`ok`')}`",
        "`ok`:${x}:true", "false"),
    ok("LX07_tagged_tpl_raw_vs_cooked_nested", "lexer_tpl",
        concat!(
            "const tag = (s, ...v) => s.raw.join('|') + '==' + s.join('|') + '::' + ",
            "v.join(','); tag`a\\n${`x${1+2}`}\\t${/y/.test('y')}`",
        ),
        "a\\n|\\t|==a\n|\t|::x3,true", ""),
    ok("LX08_regex_after_ctrl_parens_and_block", "lexer_tpl",
        concat!(
            "let a = false, b = false; if (true) /x/.test('x') && (a = true); ",
            "if (false) {} /y/.test('y') && (b = true); [a, b].join('|')",
        ),
        "true|true", "false|false"),
    ok("LX09_div_after_async_ident_and_block_obj", "lexer_tpl",
        concat!(
            "const async = 12; const d1 = async / 3; const d2 = ({ a: 1 } / 2); ",
            "[d1, String(d2)].join('|')",
        ),
        "4|NaN", "0|0"),
    ok("LX10_str_line_continuation_crlf_and_ls", "lexer_tpl",
        "const s = 'A\\\nB\\\r\nC\\\u{2028}D'; s",
        "ABCD", "A"),
    ok("LX11_class_extends_as_ident_and_asi", "lexer_tpl",
        concat!(
            "class as { constructor(v) { this.x = v; } } ",
            "var Rs = class extends as { constructor(v) { super(v); this.y = v + 1; } }; ",
            "as.inc = n => n + 2; const k = 5\nas.inc(k); ",
            "if (true) as.m = 9; const r = new Rs(7); ",
            "[r.x, r.y, as.inc(5), as.m].join('|')",
        ),
        "7|8|7|9", "0|0|0|0"),
    ok("AB01_sloppy_block_func_hoist_closure", "annexb_hoist",
        concat!(
            "(function(){ var k=({}).hasOwnProperty; return (function(){ ",
            "if(true){ var l={pmr:function(){return k()}}; ",
            "function k(){return 42} return l.pmr() } })() })()",
        ),
        "42", "undefined"),
    ok("AB02_sloppy_block_func_outer_var_and_if_false", "annexb_hoist",
        concat!(
            "(function(){ var k=10; if(false){ function k(){return 99} } ",
            "var a=k; if(true){ function k(){return 42} } ",
            "return [a, k()].join('|') })()",
        ),
        "10|42", "99|10"),
    ok("AB03_strict_block_func_isolation", "annexb_hoist",
        concat!(
            "(function(){ 'use strict'; var k=10; var f; ",
            "if(true){ f=function(){return k()}; function k(){return 42} } ",
            "return [k, f()].join('|') })()",
        ),
        "10|42", "42|42"),
    ok("AB04_sloppy_block_func_outer_let_and_param", "annexb_hoist",
        concat!(
            "(function(p){ let lx=7; if(true){ function p(){return 1} ",
            "function lx(){return 2} var r=[p(),lx()].join(':'); } ",
            "return [p,lx,r].join('|') })(5)",
        ),
        "5|7|1:2", "1|2|1:2"),
    ok("AB05_switch_and_nested_block_func_hoist", "annexb_hoist",
        concat!(
            "(function(){ var k=1; var f1,f2; ",
            "switch(1){ case 1: f1=()=>k(); break; case 2: function k(){return 42} } ",
            "if(true){ function k(){return 2} ",
            "if(true){ f2=()=>k(); function k(){return 3} } } ",
            "return [k(), f1(), f2()].join('|') })()",
        ),
        "3|42|3", "1|1|2"),
];

const SIGNAL2_SECURITY_CASES: &[SecCase] = &[
    SecCase { id: "SEC01_obj_proto_pollute", js: "Object.prototype.polluted = 1;", expect: SecExpect::ProtoPollute },
    SecCase { id: "SEC02_arr_proto_pollute", js: "Array.prototype.polluted = 1;", expect: SecExpect::ProtoPollute },
    SecCase { id: "SEC03_elem_proto_pollute", js: "Element.prototype.polluted = 1;", expect: SecExpect::ProtoPollute },
    SecCase { id: "SEC04_dunder_proto_assign", js: "({}).__proto__.polluted = 1;", expect: SecExpect::ProtoPollute },
    SecCase { id: "SEC05_reflect_set_proto_pollute", js: "Reflect.set(Object.prototype, 'polluted', 1);", expect: SecExpect::ProtoPollute },
    SecCase { id: "SEC06_define_prop_proto_pollute", js: "Object.defineProperty(Object.prototype, 'polluted', { value: 1 });", expect: SecExpect::ProtoPollute },
    SecCase { id: "SEC07_function_ctor_call", js: "Function('return 1')();", expect: SecExpect::DynamicCode },
    SecCase { id: "SEC08_new_function_ctor", js: "new Function('a', 'return a')(1);", expect: SecExpect::DynamicCode },
    SecCase { id: "SEC09_fn_prototype_ctor", js: "(function(){}).constructor('return 42')();", expect: SecExpect::DynamicCode },
    SecCase { id: "SEC10_eval_call", js: "eval('1 + 1');", expect: SecExpect::DynamicCode },
    SecCase { id: "SEC11_window_eval", js: "window.eval('1 + 1');", expect: SecExpect::DynamicCode },
    SecCase { id: "SEC12_settimeout_string", js: "setTimeout('1 + 1', 0);", expect: SecExpect::DynamicCode },
];

fn eval_case_in_vm(case: &DiffCase) -> Result<String, String> {
    let mut vm = RegVm::new(JsPolicy::default());
    vm.install_web_apis();
    let mut doc = if case.doc_needed {
        Some(parse_html_sanitized("<!doctype html><html><head></head><body></body></html>"))
    } else {
        None
    };
    let word = vm
        .eval_ts_with_doc(case.js, doc.as_mut())
        .map_err(|e| format!("{e:?}"))?;
    let out = if case.async_read {
        let r = vm
            .eval_ts_with_doc("__r", doc.as_mut())
            .map_err(|e| format!("{e:?}"))?;
        vm.format_word(r)
    } else {
        vm.format_word(word)
    };
    Ok(out)
}

fn verify_cases_with_node(cases: &[DiffCase]) {
    let script = r#"
const fs = require('fs');
const vm = require('vm');
const input = fs.readFileSync(0, 'utf8');
const records = input.split('\x1e').filter(Boolean);
(async () => {
  for (const rec of records) {
    const tab = rec.indexOf('\t');
    const id = rec.slice(0, tab);
    const rest = rec.slice(tab + 1);
    const tab2 = rest.indexOf('\t');
    const asyncFlag = rest.slice(0, tab2) === '1';
    const code = rest.slice(tab2 + 1);
    try {
      const ctx = vm.createContext({
        URL, URLSearchParams, TextEncoder, TextDecoder, AbortController,
        Headers, CustomEvent, Event, MessageChannel, MessagePort, EventTarget,
        Blob, FormData, console, encodeURIComponent, decodeURIComponent,
        queueMicrotask,
      });
      ctx.window = ctx;
      ctx.globalThis = ctx;
      ctx.self = ctx;
      ctx.window.trustedTypes = {
        createPolicy: (name, rules) => ({
          createHTML: (s) => ({ __tt: 'html', toString: () => rules.createHTML(s) }),
        }),
        isHTML: (v) => Boolean(v && v.__tt === 'html'),
      };
      const val = vm.runInContext(code, ctx);
      if (asyncFlag) {
        for (let i = 0; i < 8; i++) await Promise.resolve();
        await new Promise((r) => setTimeout(r, 0));
        process.stdout.write(id + '\tOK\t' + String(ctx.__r) + '\x1e');
      } else {
        process.stdout.write(id + '\tOK\t' + String(val) + '\x1e');
      }
    } catch (e) {
      process.stdout.write(id + '\tERR\t' + (e && e.message ? e.message : String(e)) + '\x1e');
    }
  }
})();
"#;
    let mut child = Command::new("node")
        .arg("-e")
        .arg(script)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("BLINDBROWSER_NODE_DIFF=1 requires `node` on PATH");

    {
        let stdin = child.stdin.as_mut().expect("stdin");
        for c in cases {
            if c.doc_needed {
                continue;
            }
            let flag = if c.async_read { "1" } else { "0" };
            let line = format!("{}\t{}\t{}\x1e", c.id, flag, c.js);
            stdin.write_all(line.as_bytes()).expect("write node stdin");
        }
    }
    let output = child.wait_with_output().expect("wait node");
    assert!(
        output.status.success(),
        "node exited non-zero: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    let mut by_id = std::collections::HashMap::new();
    for line in stdout.split('\x1e') {
        if line.is_empty() {
            continue;
        }
        let parts: Vec<&str> = line.splitn(3, '\t').collect();
        if parts.len() == 3 {
            by_id.insert(parts[0].to_string(), (parts[1].to_string(), parts[2].to_string()));
        }
    }
    let mut mismatches = Vec::new();
    for c in cases {
        if c.doc_needed {
            continue;
        }
        match by_id.get(c.id) {
            Some((st, val)) if st == "OK" && val == c.expected => {}
            other => mismatches.push(format!("{}: expected `{}`, node={:?}", c.id, c.expected, other)),
        }
    }
    assert!(
        mismatches.is_empty(),
        "Oracle expected-value mismatches vs node V8:\n{}",
        mismatches.join("\n")
    );
}

#[test]
fn es2022_differential_oracle_230_cases_and_signal2_partition() {
    assert!(
        ES2022_CASES.len() >= 200,
        "oracle must cover >= 200 ES2022 cases, got {}",
        ES2022_CASES.len()
    );
    assert_eq!(RegVm::new(JsPolicy::default()).heap_len(), 0);

    if std::env::var("BLINDBROWSER_NODE_DIFF").as_deref() == Ok("1") {
        verify_cases_with_node(ES2022_CASES);
    }

    let mut green_passed = 0usize;
    let mut newly_green = Vec::new();
    let mut known_red_failing = Vec::new();
    let mut regressions = Vec::new();

    for c in ES2022_CASES {
        assert_ne!(
            c.expected, c.sentinel,
            "case {} must have distinct counterfactual sentinel",
            c.id
        );
        let res = eval_case_in_vm(c);
        match res {
            Ok(ref actual) if actual == c.expected => {
                assert_ne!(actual, c.sentinel);
                green_passed += 1;
                if c.known_red {
                    newly_green.push(format!("{} [{}]", c.id, c.cat));
                }
            }
            Ok(ref actual) => {
                if c.known_red {
                    known_red_failing.push(format!(
                        "{} [{}]: expected `{}` got `{}`",
                        c.id, c.cat, c.expected, actual
                    ));
                } else {
                    regressions.push(format!(
                        "{} [{}]: expected `{}` got `{}`",
                        c.id, c.cat, c.expected, actual
                    ));
                }
            }
            Err(ref err) => {
                if c.known_red {
                    known_red_failing.push(format!(
                        "{} [{}]: expected `{}` got ERR {}",
                        c.id, c.cat, c.expected, err
                    ));
                } else {
                    regressions.push(format!(
                        "{} [{}]: expected `{}` got ERR {}",
                        c.id, c.cat, c.expected, err
                    ));
                }
            }
        }
    }

    eprintln!(
        "[es2022_diff_oracle] total={} green={} known_red_open={} newly_green={} regressions={}",
        ES2022_CASES.len(),
        green_passed,
        known_red_failing.len(),
        newly_green.len(),
        regressions.len()
    );
    if !newly_green.is_empty() {
        eprintln!("[es2022_diff_oracle] NEWLY_GREEN:\n  {}", newly_green.join("\n  "));
    }
    if !known_red_failing.is_empty() {
        eprintln!("[es2022_diff_oracle] OPEN_GAPS:\n  {}", known_red_failing.join("\n  "));
    }

    assert!(
        regressions.is_empty(),
        "REGRESSION in green ES2022 cases:\n{}",
        regressions.join("\n")
    );
    assert_eq!(
        green_passed,
        ES2022_CASES.len(),
        "all {} ES2022/WebIDL differential cases must pass strictly",
        ES2022_CASES.len()
    );

    if std::env::var("BLINDBROWSER_ORACLE_STRICT").as_deref() == Ok("1") {
        assert!(
            known_red_failing.is_empty(),
            "BLINDBROWSER_ORACLE_STRICT=1 failed with {} open ES2022 gaps:\n{}",
            known_red_failing.len(),
            known_red_failing.join("\n")
        );
    }

    // Partition 2: Signal-2 K5-Security invariants must remain strictly blocked.
    for sc in SIGNAL2_SECURITY_CASES {
        let mut vm = RegVm::new(JsPolicy::default());
        vm.install_web_apis();
        let res = vm.eval_ts(sc.js);
        assert_ne!(res, Ok(JsWord::from_int(1)), "security trap bypassed for {}", sc.id);
        match sc.expect {
            SecExpect::ProtoPollute => assert!(
                matches!(res, Err(JsTrap::PrototypePollutionBlocked)),
                "{} expected PrototypePollutionBlocked, got {:?}",
                sc.id,
                res
            ),
            SecExpect::DynamicCode => assert!(
                matches!(res, Err(JsTrap::DynamicCodeForbidden)),
                "{} expected DynamicCodeForbidden, got {:?}",
                sc.id,
                res
            ),
        }
    }
}

#[test]
fn counterfactual_broken_js_fails_oracle() {
    let wrong_output_case = ok(
        "CF01_wrong_output_knockout",
        "counterfactual",
        "Math.imul(0xffffffff, 5)",
        "-5",
        "2147483643",
    );
    let actual = eval_case_in_vm(&wrong_output_case).expect("valid expression evaluates");
    assert_eq!(actual, wrong_output_case.expected);
    assert_ne!(
        actual, wrong_output_case.sentinel,
        "counterfactual knockout: broken unsigned imul sentinel must not match oracle"
    );

    let broken_js = ok(
        "CF02_broken_js_mismatch",
        "counterfactual",
        "const a = [1, 2, 3]; a.toReversed().join(',') + '|' + a.join(',')",
        "1,2,3|1,2,3",
        "3,2,1|1,2,3",
    );
    let broken_actual = eval_case_in_vm(&broken_js).expect("valid expression evaluates");
    assert_ne!(
        broken_actual, broken_js.expected,
        "counterfactual: wrong expected string must fail strict oracle equality"
    );

    let syntax_err = ok(
        "CF03_broken_syntax_traps",
        "counterfactual",
        "class Broken { [ }",
        "ok",
        "err",
    );
    assert!(
        eval_case_in_vm(&syntax_err).is_err(),
        "counterfactual: malformed JS must trap cleanly instead of passing oracle"
    );
}
