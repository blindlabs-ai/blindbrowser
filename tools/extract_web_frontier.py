#!/usr/bin/env python3
"""5-Second Static Top-100 / YouTube WebIDL & Builtin Frontier Extractor.

Scans cached Top-20/Top-100 and YouTube JS bundles, diffs extracted WebIDL
constructors and ES2022 builtins against blindbrowser's live Rust VM tables
(`src/webapi/reg_webapi.rs`, `src/vm/reg_vm.rs`, `src/vm/reg_intrinsics*.rs`,
`src/vm/reg_vm_ic.rs`, `src/vm/reg_vm_call.rs`), writes `/tmp/web_frontier_diff.json`,
and prints ranked missing Top-30 tables.
"""

from __future__ import annotations

import argparse
import glob
import hashlib
import json
import os
import re
import time
from collections import Counter, defaultdict
from pathlib import Path
from typing import Dict, Iterable, List, Set, Tuple

REPO_ROOT = Path(
    os.environ.get("BLINDBROWSER_ROOT") or Path(__file__).resolve().parent.parent
)
SRC_DIR = REPO_ROOT / "src"
OUT_JSON = Path("/tmp/web_frontier_diff.json")

DEFAULT_PATTERNS = [
    "/tmp/yt_kevlar.js",
    "/tmp/w4p_youtube_external_*.js",
    "/tmp/yt_*.js",
    "/tmp/w4_live_corpus/*.js",
    "/tmp/top100_cache/*/ext/*.js",
    "/tmp/pf_*.js",
    "/tmp/cf_*.js",
    "/tmp/apnews_*.js",
    "/tmp/w4p_*.js",
    "/tmp/w3t1_*.js",
    "/tmp/w5_fail_*.js",
    "/tmp/w6_*.js",
    "/tmp/w6b_*.js",
]

JS_KEYWORDS = {
    "Array", "Boolean", "Date", "Error", "EvalError", "Function", "Infinity",
    "JSON", "Map", "Math", "NaN", "Number", "Object", "Promise", "Proxy",
    "RangeError", "ReferenceError", "Reflect", "RegExp", "Set", "String",
    "Symbol", "SyntaxError", "TypeError", "URIError", "Uint8Array", "WeakMap",
    "WeakRef", "WeakSet", "BigInt",
}

NON_GLOBAL_SINGLE_FILE_NOISE = {
    "Closure", "Polymer", "PolymerElement", "PolymerLegacy", "ShadyDOM",
    "ShadyCSS", "CustomElements", "WebComponents", "Module", "Exports",
}

RE_STR_LIT = re.compile(r'"([^"\\]*(?:\\.[^"\\]*)*)"')


def read_text(path: Path) -> str:
    return path.read_text(encoding="utf-8", errors="replace")


def extract_between(text: str, start_marker: str, end_marker: str) -> str:
    i = text.find(start_marker)
    if i < 0:
        return ""
    j = text.find(end_marker, i + len(start_marker))
    if j < 0:
        return text[i:]
    return text[i:j]


def extract_str_literals(block: str) -> Set[str]:
    out: Set[str] = set()
    for m in RE_STR_LIT.finditer(block):
        s = m.group(1)
        if s and not s.startswith("\\x01") and not s.startswith("\x01"):
            out.add(s)
    return out


def parse_rust_inventory() -> Dict[str, Set[str]]:
    webapi_dir = SRC_DIR / "webapi"
    vm_dir = SRC_DIR / "vm"
    const_webapi_p = SRC_DIR / "constants" / "webapi.rs"
    webapi_parts = [read_text(webapi_dir / "reg_webapi.rs")]
    for sub_p in sorted(webapi_dir.glob("webapi_*.rs")):
        webapi_parts.append(read_text(sub_p))
    if const_webapi_p.is_file():
        webapi_parts.append(read_text(const_webapi_p))
    webapi_rs = "\n".join(webapi_parts)
    vm_rs = read_text(vm_dir / "reg_vm.rs")
    intr_rs = read_text(vm_dir / "reg_intrinsics.rs")
    intr_std_rs = read_text(vm_dir / "reg_intrinsics_std.rs")
    intr_val_rs = read_text(vm_dir / "reg_intrinsics_val.rs")
    vm_ic_rs = read_text(vm_dir / "reg_vm_ic.rs")
    vm_call_rs = read_text(vm_dir / "reg_vm_call.rs")

    webapi_ctors: Set[str] = set()
    ctors_block = extract_between(webapi_rs, "const WEBAPI_CTORS:", "];\n")
    for m in re.finditer(r'global_name:\s*"([^"]+)"', ctors_block):
        webapi_ctors.add(m.group(1))
    webidl_table_path = webapi_dir / "webidl_table.rs"
    if webidl_table_path.is_file() and "WEBIDL_DAG" in webapi_rs:
        dag_block = extract_between(read_text(webidl_table_path), "const WEBIDL_DAG:", "];\n")
        for m in re.finditer(r'\("([^"]+)",\s*(?:None|Some\("[^"]+"\))\)', dag_block):
            webapi_ctors.add(m.group(1))

    global_fns: Set[str] = set()
    gf_block = extract_between(webapi_rs, "const GLOBAL_FN_DESCS:", "];\n")
    for m in re.finditer(r'global_name:\s*"([^"]+)"', gf_block):
        global_fns.add(m.group(1))

    host_globals: Set[str] = set()
    hg_block = extract_between(vm_rs, "const HOST_GLOBALS:", "];\n")
    for m in re.finditer(r'\("([^"]+)",\s*HostBuiltin::', hg_block):
        host_globals.add(m.group(1))

    native_globals: Set[str] = set()
    nat_block = extract_between(vm_rs, "let natives:", "];\n")
    for m in re.finditer(r'\("([^"]+)",\s*NativeFn::', nat_block):
        native_globals.add(m.group(1))

    all_globals = webapi_ctors | global_fns | host_globals | native_globals

    # Symbol.* static props
    sym_block = extract_between(vm_rs, "fn get_symbol_static_prop", "pub fn set_page_url")
    symbol_props = extract_str_literals(sym_block)

    # Object.* static methods (+ Object.prototype methods inherited on Object)
    obj_static = set()
    obj_block = extract_between(intr_rs, "fn call_object_static(", "fn is_builtin_proto_host(")
    for m in re.finditer(r'"([A-Za-z0-9_]+)"\s*(?:\||=>)', obj_block):
        obj_static.add(m.group(1))
    obj_val_block = extract_between(intr_val_rs, "HostBuiltin::Object => &[", "],")
    obj_static |= extract_str_literals(obj_val_block)
    obj_proto_methods = extract_str_literals(extract_between(vm_ic_rs, "const OBJECT_METHODS:", ";"))
    obj_static |= obj_proto_methods

    # Reflect.* methods
    reflect_block = extract_between(vm_call_rs, "fn exec_reflect_method(", "fn exec_date_method(")
    reflect_methods: Set[str] = set()
    for m in re.finditer(r'^\s*"([A-Za-z0-9_]+)"\s*=>', reflect_block, re.MULTILINE):
        reflect_methods.add(m.group(1))

    # Array.prototype.* and Array.*
    arr_proto = extract_str_literals(extract_between(vm_ic_rs, "const ARRAY_METHODS:", ";"))
    arr_call_block = extract_between(intr_rs, "fn call_array_method(", "fn extract_regexp(")
    for m in re.finditer(r'"([A-Za-z0-9_]+)"\s*(?:\||=>)', arr_call_block):
        arr_proto.add(m.group(1))
    arr_static = extract_str_literals(extract_between(intr_val_rs, "HostBuiltin::Array => &[", "],"))

    # String.prototype.* and String.*
    str_proto = extract_str_literals(extract_between(vm_ic_rs, "const STRING_METHODS:", ";"))
    str_call_block = extract_between(intr_rs, "fn call_string_method(", "fn call_object_static(")
    for m in re.finditer(r'"([A-Za-z0-9_]+)"\s*(?:\||=>)', str_call_block):
        str_proto.add(m.group(1))
    str_static = {"fromCharCode", "fromCodePoint", "raw"} & (
        extract_str_literals(extract_between(intr_rs, "Some(NativeFn::StringCtor)", "Some(NativeFn::NumberCtor)"))
        | extract_str_literals(extract_between(intr_val_rs, "Some(NativeFn::StringCtor)", "Some(NativeFn::NumberCtor)"))
    )

    # Promise.*
    promise_static = extract_str_literals(extract_between(intr_val_rs, "HostBuiltin::Promise => &[", "],"))

    # Number.*
    number_static = extract_str_literals(
        extract_between(intr_val_rs, "Some(NativeFn::NumberCtor)", "if let Some(v) = num_const")
    )
    number_static |= extract_str_literals(
        extract_between(intr_val_rs, "Some(NativeFn::NumberCtor) => {", "}\n                }\n                _ => {}")
    )
    number_static |= extract_str_literals(
        extract_between(intr_rs, "Some(NativeFn::NumberCtor) => match name {", "_ => {}")
    )

    # Math.*
    math_static = extract_str_literals(extract_between(intr_val_rs, "HostBuiltin::Math => &[", "],"))
    math_consts = {"PI", "E", "LN2", "LN10", "LOG2E", "LOG10E", "SQRT2", "SQRT1_2"}
    math_static |= math_consts

    # document.* (methods + props + Object.prototype methods)
    doc_members: Set[str] = set()
    doc_members |= extract_str_literals(extract_between(webapi_rs, "const METHODS_DOCUMENT:", ";"))
    doc_members |= extract_str_literals(extract_between(webapi_rs, "const METHODS_NODE:", ";"))
    doc_members |= extract_str_literals(extract_between(webapi_rs, "const METHODS_EVENT_TARGET:", ";"))
    doc_members |= extract_str_literals(extract_between(intr_val_rs, "HostBuiltin::Document => &[", "],"))
    doc_prop_block = extract_between(intr_val_rs, "HostBuiltin::Document => {", "if let Some(c) = node_type_const")
    doc_members |= extract_str_literals(doc_prop_block)
    doc_std_block = extract_between(intr_std_rs, "HostBuiltin::Document => {", "_ if is_object_proto_method")
    doc_members |= extract_str_literals(doc_std_block)
    doc_members |= {"ELEMENT_NODE", "TEXT_NODE", "COMMENT_NODE", "DOCUMENT_NODE", "DOCUMENT_FRAGMENT_NODE"}
    doc_members |= obj_proto_methods

    # Element.prototype.* / Node.prototype.* / HTMLElement.prototype.*
    elem_members: Set[str] = set()
    for cname in ("METHODS_ELEMENT", "METHODS_HTML_ELEMENT", "METHODS_NODE", "METHODS_EVENT_TARGET"):
        elem_members |= extract_str_literals(extract_between(webapi_rs, f"const {cname}:", ";"))
    elem_webapi_block = extract_between(webapi_rs, "fn try_call_elem_webapi_method(", "fn sync_dom_token_list_props(")
    for m in re.finditer(r'"([A-Za-z0-9_]+)"\s*(?:\||=>)', elem_webapi_block):
        elem_members.add(m.group(1))
    elem_prop_block = extract_between(intr_val_rs, "if let Some(eid) = obj.as_elem_id()", "if name != \"prototype\"")
    elem_members |= extract_str_literals(elem_prop_block)
    elem_members |= {"classList", "dataset", "style"} | obj_proto_methods
    # Also reflected_html_attr
    refl_block = extract_between(intr_val_rs, "fn reflected_html_attr(", "fn ")
    if not refl_block:
        idx = intr_val_rs.find("fn reflected_html_attr")
        if idx >= 0:
            refl_block = intr_val_rs[idx : idx + 2500]
    elem_members |= extract_str_literals(refl_block)

    # window.* lower-case / global props & methods
    win_members = set(all_globals)
    win_members |= extract_str_literals(extract_between(intr_val_rs, "HostBuiltin::Window => {", "HostBuiltin::Location =>"))
    win_members |= extract_str_literals(extract_between(intr_val_rs, "HostBuiltin::Window => &[", "],"))
    win_members |= extract_str_literals(extract_between(webapi_rs, "const METHODS_WINDOW:", ";"))

    return {
        "webapi_ctors": webapi_ctors,
        "all_globals": all_globals,
        "symbol_props": symbol_props,
        "object_static": obj_static,
        "reflect_methods": reflect_methods,
        "array_proto": arr_proto,
        "array_static": arr_static,
        "string_proto": str_proto,
        "string_static": str_static,
        "promise_static": promise_static,
        "number_static": number_static,
        "math_static": math_static,
        "document_members": doc_members,
        "element_members": elem_members,
        "window_members": win_members,
    }


def collect_bundle_files(extra_paths: List[str]) -> List[Tuple[Path, str]]:
    candidates: List[Path] = []
    seen_paths: Set[Path] = set()
    for pat in DEFAULT_PATTERNS + extra_paths:
        for p_str in sorted(glob.glob(pat)):
            p = Path(p_str)
            if p.is_file() and p not in seen_paths:
                seen_paths.add(p)
                candidates.append(p)
    # Deduplicate identical contents (e.g., youtube_ext0 vs w4p_youtube_external_0)
    unique: List[Tuple[Path, str]] = []
    seen_hashes: Set[str] = set()
    for p in candidates:
        data = p.read_bytes()
        if len(data) < 64:
            continue
        h = hashlib.sha256(data).hexdigest()
        if h in seen_hashes:
            continue
        seen_hashes.add(h)
        unique.append((p, data.decode("utf-8", errors="replace")))
    return unique


def bundle_site_key(path: Path) -> str:
    if "top100_cache" in path.parts:
        idx = path.parts.index("top100_cache")
        if idx + 1 < len(path.parts):
            return path.parts[idx + 1]
    stem = path.stem
    for prefix in ("pf_", "cf_", "w4p_", "w3t1_", "w5_fail_", "w6b_", "w6_"):
        if stem.startswith(prefix):
            stem = stem[len(prefix) :]
            break
    if stem.startswith(("yt_", "youtube", "kevlar")):
        return "youtube"
    if stem.startswith(("cj_", "g3_", "g9_")):
        stem = stem[3:]
    return stem.split("_")[0]


def is_plausible_web_ctor(name: str, is_global_prefixed: bool, site_count: int) -> bool:
    if len(name) < 3:
        return False
    if name.isupper() and len(name) > 4:
        # ALL_CAPS constants like NODE_ENV, MAX_SAFE_INTEGER, YT_CFG (keep short ones like URL, CSS, DOM, SVG)
        return False
    if "_" in name:
        return False
    if any(ch.isdigit() for ch in name) and not any(
        tag in name for tag in ("2D", "3D", "Uint", "Int", "Float", "Big", "SHA", "AES", "ECDH", "PBKDF", "HKDF", "HMAC", "WebGL2", "RTCDTMF", "XPath", "DOM", "HTML")
    ):
        return False
    if is_global_prefixed:
        return True
    if site_count >= 2:
        return True
    # Single-bundle heuristic: real WebIDL / ES names are >= 4 chars, not Closure minified 3-char tokens like `Qfa` or `Bba`,
    # and usually either match WebIDL naming or are >= 6 alpha chars without trailing lowercase-only random suffixes.
    if len(name) >= 5 and name not in NON_GLOBAL_SINGLE_FILE_NOISE:
        return True
    return False


# Compiled scan regexes
RE_WIN_CTOR = re.compile(r"\b(?:window|self|globalThis)\.(?P<name>[A-Z][A-Za-z0-9_]{2,})\b")
RE_NEW_CTOR = re.compile(r"\bnew\s+(?:(?:window|self|globalThis)\.)?(?P<name>[A-Z][A-Za-z0-9_]{2,})\s*\(")
RE_INST_CTOR = re.compile(r"\binstanceof\s+(?:(?:window|self|globalThis)\.)?(?P<name>[A-Z][A-Za-z0-9_]{2,})\b")
RE_EXT_CTOR = re.compile(r"\bextends\s+(?:(?:window|self|globalThis)\.)?(?P<name>[A-Z][A-Za-z0-9_]{2,})\b")
RE_PROTO_CTOR = re.compile(r"\b(?P<name>[A-Z][A-Za-z0-9_]{2,})\.prototype\b")

RE_WIN_PROP = re.compile(r"\b(?:window|self|globalThis)\.([a-z_$][A-Za-z0-9_$]{2,})\b")
RE_DOC_PROP = re.compile(r"\bdocument\.([A-Za-z_$][A-Za-z0-9_$]{1,})\b")
RE_ELEM_PROTO = re.compile(r"\b(?:Element|HTMLElement|Node)\.prototype\.([A-Za-z_$][A-Za-z0-9_$]{1,})\b")
RE_OBJ_PROP = re.compile(r"\bObject\.([A-Za-z_$][A-Za-z0-9_$]{1,})\b")
RE_REFLECT_PROP = re.compile(r"\bReflect\.([A-Za-z_$][A-Za-z0-9_$]{1,})\b")
RE_SYMBOL_PROP = re.compile(r"\bSymbol\.([A-Za-z_$][A-Za-z0-9_$]{1,})\b")
RE_ARR_PROTO = re.compile(r"\bArray\.prototype\.([A-Za-z_$][A-Za-z0-9_$]{1,})\b")
RE_ARR_STATIC = re.compile(r"\bArray\.([A-Za-z_$][A-Za-z0-9_$]{1,})\b")
RE_STR_PROTO = re.compile(r"\bString\.prototype\.([A-Za-z_$][A-Za-z0-9_$]{1,})\b")
RE_PROMISE_STATIC = re.compile(r"\bPromise\.([A-Za-z_$][A-Za-z0-9_$]{1,})\b")
RE_NUMBER_STATIC = re.compile(r"\bNumber\.([A-Za-z_$][A-Za-z0-9_$]{1,})\b")


def scan_bundles(bundles: List[Tuple[Path, str]]) -> dict:
    ctor_total: Counter[str] = Counter()
    ctor_global_hits: Counter[str] = Counter()
    ctor_sites: Dict[str, Set[str]] = defaultdict(set)
    ctor_bundles: Dict[str, Set[str]] = defaultdict(set)
    ctor_kinds: Dict[str, Set[str]] = defaultdict(set)

    ns_counts: Dict[str, Counter[str]] = {
        "window_prop": Counter(),
        "document": Counter(),
        "element_proto": Counter(),
        "object": Counter(),
        "reflect": Counter(),
        "symbol": Counter(),
        "array_proto": Counter(),
        "array_static": Counter(),
        "string_proto": Counter(),
        "promise": Counter(),
        "number": Counter(),
    }
    ns_sites: Dict[str, Dict[str, Set[str]]] = {k: defaultdict(set) for k in ns_counts}

    for path, text in bundles:
        site = bundle_site_key(path)
        bname = path.name

        for kind, rx, is_g in (
            ("window", RE_WIN_CTOR, True),
            ("new", RE_NEW_CTOR, False),
            ("instanceof", RE_INST_CTOR, False),
            ("extends", RE_EXT_CTOR, False),
            ("prototype", RE_PROTO_CTOR, False),
        ):
            for m in rx.finditer(text):
                name = m.group("name")
                ctor_total[name] += 1
                if is_g:
                    ctor_global_hits[name] += 1
                ctor_sites[name].add(site)
                ctor_bundles[name].add(bname)
                ctor_kinds[name].add(kind)

        for key, rx in (
            ("window_prop", RE_WIN_PROP),
            ("document", RE_DOC_PROP),
            ("element_proto", RE_ELEM_PROTO),
            ("object", RE_OBJ_PROP),
            ("reflect", RE_REFLECT_PROP),
            ("symbol", RE_SYMBOL_PROP),
            ("array_proto", RE_ARR_PROTO),
            ("array_static", RE_ARR_STATIC),
            ("string_proto", RE_STR_PROTO),
            ("promise", RE_PROMISE_STATIC),
            ("number", RE_NUMBER_STATIC),
        ):
            for m in rx.finditer(text):
                ident = m.group(1)
                if key == "array_static" and ident == "prototype":
                    continue
                if key == "string_proto" and ident == "prototype":
                    continue
                ns_counts[key][ident] += 1
                ns_sites[key][ident].add(site)

    return {
        "ctor_total": ctor_total,
        "ctor_global_hits": ctor_global_hits,
        "ctor_sites": ctor_sites,
        "ctor_bundles": ctor_bundles,
        "ctor_kinds": ctor_kinds,
        "ns_counts": ns_counts,
        "ns_sites": ns_sites,
    }


def rank_missing_ctors(scan: dict, inv: Dict[str, Set[str]]) -> List[dict]:
    known = inv["all_globals"] | JS_KEYWORDS
    rows: List[dict] = []
    for name, total in scan["ctor_total"].items():
        if name in known:
            continue
        ghits = scan["ctor_global_hits"][name]
        scount = len(scan["ctor_sites"][name])
        bcount = len(scan["ctor_bundles"][name])
        if not is_plausible_web_ctor(name, ghits > 0, scount):
            continue
        # Score prioritizes cross-site prevalence + global window.X refs + usage frequency
        score = (scount * 1000) + (500 if ghits > 0 else 0) + min(total, 500)
        rows.append(
            {
                "name": name,
                "score": score,
                "sites": scount,
                "bundles": bcount,
                "global_refs": ghits,
                "total_hits": total,
                "kinds": sorted(scan["ctor_kinds"][name]),
                "site_list": sorted(scan["ctor_sites"][name])[:6],
            }
        )
    rows.sort(key=lambda r: (-r["score"], -r["total_hits"], r["name"]))
    return rows


def rank_missing_builtins(scan: dict, inv: Dict[str, Set[str]], include_window: bool = False) -> List[dict]:
    ns_map = [
        ("Object", "object", inv["object_static"] | {"prototype"}),
        ("Reflect", "reflect", inv["reflect_methods"]),
        ("Symbol", "symbol", inv["symbol_props"]),
        ("Array.prototype", "array_proto", inv["array_proto"]),
        ("Array", "array_static", inv["array_static"]),
        ("String.prototype", "string_proto", inv["string_proto"]),
        ("Promise", "promise", inv["promise_static"] | {"prototype"}),
        ("Number", "number", inv["number_static"] | {"prototype"}),
        ("document", "document", inv["document_members"]),
        ("Element.prototype", "element_proto", inv["element_members"]),
    ]
    if include_window:
        ns_map = [("window", "window_prop", inv["window_members"])]
    rows: List[dict] = []
    for label, key, known in ns_map:
        for ident, hits in scan["ns_counts"][key].items():
            if ident in known:
                continue
            # Filter tiny minified/internal noise on window/document
            if key in ("window_prop", "document") and len(ident) <= 2:
                continue
            if ident.startswith("_") or ident.startswith("$"):
                continue
            scount = len(scan["ns_sites"][key][ident])
            score = (scount * 1000) + min(hits, 500)
            rows.append(
                {
                    "api": f"{label}.{ident}",
                    "namespace": label,
                    "member": ident,
                    "score": score,
                    "sites": scount,
                    "total_hits": hits,
                    "site_list": sorted(scan["ns_sites"][key][ident])[:6],
                }
            )
    rows.sort(key=lambda r: (-r["score"], -r["total_hits"], r["api"]))
    return rows


def main() -> int:
    ap = argparse.ArgumentParser(description="Extract WebIDL & ES2022 frontier from cached JS bundles.")
    ap.add_argument("--extra", nargs="*", default=[], help="Extra glob patterns for JS bundles")
    ap.add_argument("--top", type=int, default=30, help="Top-N rows to print")
    ap.add_argument("--out", type=Path, default=OUT_JSON, help="Output JSON diff path")
    args = ap.parse_args()

    t0 = time.monotonic()
    inv = parse_rust_inventory()
    bundles = collect_bundle_files(args.extra)
    scan = scan_bundles(bundles)
    missing_ctors = rank_missing_ctors(scan, inv)
    missing_builtins = rank_missing_builtins(scan, inv, include_window=False)
    missing_window_props = rank_missing_builtins(scan, inv, include_window=True)
    elapsed = time.monotonic() - t0

    total_bytes = sum(len(t.encode("utf-8", errors="replace")) for _, t in bundles)
    payload = {
        "elapsed_sec": round(elapsed, 3),
        "bundle_count": len(bundles),
        "total_bytes": total_bytes,
        "bundles": [str(p) for p, _ in bundles],
        "inventory_counts": {k: len(v) for k, v in inv.items()},
        "missing_ctors_top30": missing_ctors[:30],
        "missing_builtins_top30": missing_builtins[:30],
        "missing_window_props_top30": missing_window_props[:30],
        "missing_ctors_all": missing_ctors[:150],
        "missing_builtins_all": missing_builtins[:200],
    }
    args.out.write_text(json.dumps(payload, indent=2), encoding="utf-8")

    print(
        f"Scanned {len(bundles)} unique JS bundles ({total_bytes / 1_048_576:.2f} MiB) "
        f"in {elapsed:.2f}s -> {args.out}"
    )
    print(
        f"VM inventory: WEBAPI_CTORS={len(inv['webapi_ctors'])}, "
        f"all_globals={len(inv['all_globals'])}, Object.*={len(inv['object_static'])}, "
        f"Reflect.*={len(inv['reflect_methods'])}, Symbol.*={len(inv['symbol_props'])}, "
        f"Array.prototype.*={len(inv['array_proto'])}"
    )
    print(f"\n=== TOP-{args.top} MISSING WEBIDL / GLOBAL CONSTRUCTORS ===")
    for i, r in enumerate(missing_ctors[: args.top], 1):
        print(
            f"{i:2d}. {r['name']:30s} sites={r['sites']:2d} glob={r['global_refs']:3d} "
            f"hits={r['total_hits']:4d} kinds={','.join(r['kinds'])}"
        )

    print(f"\n=== TOP-{args.top} MISSING ES2022 BUILTINS & DOM MEMBERS ===")
    for i, r in enumerate(missing_builtins[: args.top], 1):
        print(
            f"{i:2d}. {r['api']:40s} sites={r['sites']:2d} hits={r['total_hits']:4d} "
            f"({','.join(r['site_list'])})"
        )

    print(f"\n=== TOP-15 MISSING WINDOW PROPS ===")
    for i, r in enumerate(missing_window_props[:15], 1):
        print(
            f"{i:2d}. {r['api']:40s} sites={r['sites']:2d} hits={r['total_hits']:4d} "
            f"({','.join(r['site_list'])})"
        )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
