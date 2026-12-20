# BlindBrowser + ZeroRun V2 (`v0.0.2.11` Alpha)

**Release `v0.0.2.11` (Cargo package `0.0.2-rev.11`, Alpha):** Zero-dependency, `#![forbid(unsafe_code)]`, W^X-enforced secure browser engine, HTML5/CSS3/SVG/Canvas2D layout pipeline, capability-gated non-JIT 64-bit NaN-boxed register JavaScript/TypeScript runtime (`ZeroRun V2`), and native agentic copy-on-write (`CoW`) DOM engine.

Live demo running inside the isolated BlindOS desktop: **https://blindlabs.ai/os/**

## Honest Versioning Covenant (`v0.0.2.x -> v0.0.3`)

We maintain an honest pre-alpha version sequence under `v0.0.2.x` (`Cargo.toml` package version `0.0.2-rev.11`, strictly below `v0.0.3`), following the `v0.0.7 -> v0.0.2.1` reset. Under this covenant:

- **`v0.0.2.x` (Current):** Core HTML5/CSS2.1/CSS3/ES2022 engine, W^X memory & dynamic-code isolation, `< 25 ms` startup, dual-mode live/offline rendering verification, and transparent known gaps.
- **`v0.0.3` Gate:** Earned **only** when flagship mega-SPAs all render `100%` cleanly without missing async bundles or bundler runtime faults.
- **`v0.1.0` Gate:** Reserved separately for full interactive web-application usability (such as Gmail or full YouTube search-and-watch workflows) and headless Chromium visual parity.

## Quick Install (Linux `x86_64` / `aarch64`)

Prebuilt statically linked zero-dependency ELF binaries (`0 PT_INTERP`, `0 DT_NEEDED`, `< 2.5 MiB` compressed) are published on [GitHub Releases](https://github.com/blindlabs-ai/blindbrowser/releases):

```bash
curl -fsSL https://raw.githubusercontent.com/blindlabs-ai/blindbrowser/main/scripts/install.sh | bash
```

This verifies `SHA256SUMS.txt`, runs `blindbrowser --self-check --offline`, installs `blindbrowser`, `zerorun`, `cosmic_bridge`, and `bb_media_kernels_zcc` into `~/.local/bin`, and registers the Freedesktop desktop entry (`blindbrowser.desktop`, `StartupWMClass=BlindBrowser`) and SVG app icon (`blindbrowser.svg`) under `${XDG_DATA_HOME:-~/.local/share}` (running `update-desktop-database`). Supports `--no-desktop` (headless/CI), `--prefix <dir>`, `--version <ver>`, and `--uninstall` (via `bash -s -- <flags>`).

### Launch on Your Laptop

```bash
# Desktop X11/XWayland browser (native OS titlebar; pass --borderless for frameless mode)
blindbrowser https://blindlabs.ai

# Headless PNG screenshot gate (1280x720)
blindbrowser --headless --screenshot /tmp/blindlabs.png https://blindlabs.ai

# Offline self-check (DOM/JS, SSRF airlock, H.264 DoS guard, video ring)
blindbrowser --self-check --offline

# Standalone ZeroRun V2 JS/TS CLI
zerorun eval "const o = {}; Object.defineProperty(o, 'x', { get: () => 42 }); o.x"
zerorun bench
```

## What's New in `v0.0.2.11`

- **ECMA-262 Runtime & Security Hardening (`src/vm/`, `src/compiler/`):**
  - Added RegExp backreference support, `Proxy` `Symbol` traps, canonical `%ThrowTypeError%` Realm singleton, native `Function.prototype.toString` names, `DataView` / `ArrayBuffer` `@@toStringTag`, and `Object.assign` live DOM setter dispatch.
  - Replaced SipHash overhead with zero-SipHash `ShapeObj::ic_flags` and unified sorting onto a shared stable merge sort (`src/util_sort.rs`), cutting static-PIE MUSL `zerorun` by `-275 KiB`.
  - Preserved strict `W^X` Policy A isolation (`B_atk = 240/240`, `PrimordialSafe = 1.000000`), `#![forbid(unsafe_code)]` (`0` `unsafe` blocks), and `0` external crates (`Cargo.lock "source =" == 0`).
- **WebIDL, DOM, HTML5 & W3C SVG 2 Conformance (`src/webapi/`, `src/dom/`, `src/render/`, `build_webidl/`, `build_entities/`):**
  - Expanded compile-time UTF-8 sorted WebIDL tables pinned against `101/101` SHA-256 upstream spec locks (`WPT_IDLHARNESS_PASS = 1547/1574`).
  - Added unbound DOM prototype tear-offs, `DOMParser` subdocument dispatch with foreign-content `HtmlNamespace` preservation, `ShadowRoot.nodeType === 11` with `attachShadow` `NotSupportedError`, O(1)-amortized `NodeIterator`, WHATWG Constraint Validation, and `HTMLTable*` methods.
  - Added W3C SVG 2 `getBBox`, `getComputedTextLength`, `getTotalLength`, and `getPointAtLength` alongside `<foreignObject>` painting and intrinsic `getBoundingClientRect()` (`paint_font_oracle` `SVG MEAN_SSIM = 0.9862`).
- **CSS Layout, Grid, Keyframes & Media Queries (`src/css/`):**
  - Added CSS Grid `0fr` tracks and named lines, `@keyframes` `forwards|both` fill modes, anonymous table box synthesis, MQ4 `)and (` parsing, non-BFC float propagation, and `inline-block` shrink-wrap sizing (`layout_css_oracle` `HTML5 0/500, CSS 0/500`).
- **165 Formal Lean 4.36.0 Theorems & Binary Footprint (`proofs/`):**
  - Expanded machine-checked Init-only Lean `4.36.0` theorems to **`165/165`** (`30` in `proofs/BlindBrowserKernelLaws.lean` + `135` in `proofs/BlindBrowserSeamConfluence.lean`) with `0` `sorry`/`axiom`/`native_decide`.
  - Static-PIE MUSL `zerorun` stripped: **`6,042,296 B`** (`<= 6,291,456 B`; `zstd -19`: **`2,170,396 B`**), `0` `RWE` segments, `0` `PT_INTERP`, `0` `NEEDED`, `exec_frame` stack **`592 B <= 800 B`**. Full GUI+X11+airlock `blindbrowser` (`x86_64`) stripped: **`6,703,232 B`** (`<= 7,340,032 B`; `zstd -19`: **`2,540,478 B`**, `0` `RWE`/`PT_INTERP`/`NEEDED`).

## Verified `v0.0.2.11` Conformance, Footprint & Blind Holdout Scorecard

Verified across **`149/149` test targets (`898` passed, `0` failed, `0` ignored)**, **`101/101` SHA-256 pinned upstream spec locks**, **`165/165` Lean `4.36.0` theorems**, **`274/274` `es2022_diff_oracle` Node/V8 parity (`0` regressions)**, `0` files `>= 40,960 B`, `0` duplicate code groups, `0` static lint findings, `0` external crates (`Cargo.lock "source =" == 0`), and single-shot blind `1280x720` PNG visual audit against Chrome-144:

- **Single-Shot Blind Holdout (`Holdout_23`):** **`J_cal = 1.5589 < 1.80`** (`J_legacy = 1.7589`), **`fault_free = 13/15`**, **`occ_clean = 15/15`**, **`SIL_BLK = 0/15`**, **`HYD_COL = 0/15`**, `mean_recall = 0.4135`, **`0` hard visual failures across `15/15` PNG audit vs Chrome-144** (`4` Clean Pass, `1` Policy A W^X Lock, `10` Minor Visual Delta).
- **Out-of-Tree Conformance Oracles:** `WPT_IDLHARNESS_PASS = 1547/1574`, `es2022_diff_oracle = 274/274`, `layout_css_oracle` `HTML5 0/500, CSS 0/500`, `paint_font_oracle` `SVG MEAN_SSIM = 0.9862`, Policy A `B_atk = 240/240`, `PrimordialSafe = 1.000000`.

| Suite / Metric | `v0.0.2.11` Verified Result | Notes |
| :--- | :--- | :--- |
| `Holdout_23` (15 single-shot blind) | `J_cal = 1.5589 < 1.80`, `J_legacy = 1.7589`, `13/15` fault-free | `SIL_BLK = 0/15`, `HYD_COL = 0/15`, `occ_clean = 15/15`, `0` hard visual failures vs Chrome-144 |
| Workspace & Conformance Oracles | `149/149` targets (`898` pass, `0` fail, `0` skip) | `WPT_IDLHARNESS_PASS = 1547/1574`, `es2022_diff_oracle = 274/274`, `HTML5 0/500`, `CSS 0/500`, `SVG MEAN_SSIM = 0.9862` |
| Formal Proofs & Spec Locks | `165/165` Lean `4.36.0` theorems, `101/101` SHA-256 locks | `0` sorry/axiom/native_decide, `B_atk = 240/240`, `PrimordialSafe = 1.000000` |
| Static-PIE MUSL `zerorun` | `6,042,296 B` stripped (`zstd -19`: `2,170,396 B`) | `0` `RWE`, `0` `PT_INTERP`, `0` `NEEDED`, `exec_frame = 592 B <= 800 B` |
| Static-PIE MUSL `blindbrowser` (GUI+X11+airlock) | `6,703,232 B` stripped (`zstd -19`: `2,540,478 B`) | `<= 7 MiB` raw / `< 2.5 MiB` `zstd -19`, `0` `RWE`, `0` `PT_INTERP`, `0` `NEEDED` |

## Honest Remaining Frontier for `v0.0.2.12 -> v0.0.3`

1. **Minor Visual Polish & Remaining Edge Cases:** CSS `mask-image` small icon rendering, inactive tab contrast on light themes, minor right-TOC clipping/absence on select layouts, and relative URL resolution edge cases (`Invalid URL: ../..`) remain queued for `v0.0.2.12`.
2. **Policy A W^X & Post-`v0.0.2.x` Scope:** Pages invoking inline dynamic code generation (`DynamicCodeForbidden`) remain fail-closed under Policy A, and anti-bot challenges are never bypassed. CSS subgrid, WebGL/WebGPU, WebRTC, and ServiceWorker/IndexedDB remain post-`v0.0.2.x` milestones.

## What's New in `v0.0.2.10` (Historical)

- **Spec-Driven WebIDL Compiler (`specs/webidl/*.idl`, `build.rs`, `build_webidl/`):**
  - Added a zero-dependency build-time WebIDL compiler ingesting `specs/webidl/*.idl` (`cssom.idl`, `dom.idl`, `fetch.idl`, `html.idl`, `uievents.idl`, `url.idl`, `xhr.idl`) to generate `216+` interface inheritance entries, `234` `[Reflect*]` attribute descriptors, and `13` WebIDL constant tables (`Node`, `Event`, `XMLHttpRequest`, `XPathResult`, `CSSRule`, `NodeFilter`, etc.) wired directly into `ZeroRun V2` (`tests/v00210_webidl_idlharness_laws.rs`, `tests/v00210_webidl_wire_laws.rs`).
  - Added `HTMLImageElement` native host load-state wiring (`BrowserTab::set_img_load_state`) and read-only prototype accessor defaults (`naturalWidth`, `naturalHeight`, `complete`, `currentSrc`), plus WHATWG XPath 1.0 (`Document.evaluate`, `XPathEvaluator`, `src/webapi/webapi_xpath.rs`, `src/webapi/webapi_xpath_parse.rs`) recovering `https://htmx.org/docs/` (`FLT: 3 -> 0`).
  - Kept `RegVm::exec_frame` at **`48 B`** (`<= 800 B`), `v007_dom_setter_perf_laws` at **`p99 = 3.08 ms`** (`< 5.0 ms`, `heap/string delta = 0`), and **`274/274`** strict live Node/V8 ES2022 differential parity (`0` regressions).
- **WHATWG HTML5 Sec. 13 Adoption Agency & CSS Cascade Level 5 (`src/dom/`, `src/css/`):**
  - Implemented WHATWG HTML5 Section 13 Adoption Agency Algorithm (`AAA`) and foster parenting alongside entity decoding hardening (`tests/v00210_html5lib_laws.rs` `27/27`).
  - Added CSS Cascade Level 5 `@layer` priority ordering, CSS Syntax backslash-escaped class/ID selectors, Media Queries Level 4 evaluation, and CSS Grid 3-column desktop parity on `tailwind_flex` and `nextjs_layouts` (`tests/v00210_css_layer_grid_laws.rs`), with **`0` files `>= 40,960 B`**, `ripwire 0/0`, and `W^X` `GNU_STACK RW` (`0` `RWE`).
- **147 Formal Lean 4.36.0 Theorems (`proofs/`):**
  - Expanded machine-checked Init-only Lean 4.36.0 theorems to **`147`** (`30` in `proofs/BlindBrowserKernelLaws.lean` + `117` in `proofs/BlindBrowserSeamConfluence.lean`) with zero external imports and zero `sorry`/`axiom`/`native_decide` (`tests/v0026_seam_confluence_laws.rs` `16/16`).

## Verified `v0.0.2.10` Top-25, Blind-15 & Holdout Visual Scorecard (Historical)

Verified across `439/439` `blindbrowser` release tests (`59/59` test binaries) + `120/120` `cosmic_bridge` release tests = **`559/559` release tests (`0` warnings in `blindbrowser`/`cosmic_bridge`)**, **`274/274` strict live Node/V8 ES2022 parity (`0` regressions)**, `147` Lean 4.36.0 proofs, `0` files `>= 40,960 B`, `ripwire 0/0` (`0` duplicate code groups, `0` lint findings), `0` external crates (`Cargo.lock "source =" == 0`), and calibrated `1280x720` live HTTPS visual comparison against Chromium:

- **15-Site Single-Shot Unsealed Holdout (`Holdout_6`):** **`J_cal = 1.1408`**, **`J_legacy = 1.3408`**, **`14/15` fault-free**, **`15/15` `occ_clean`**, **`0/15` silent blanks (`SIL_BLK`)**, **`0/15` hydration collapses (`HYD_COL`)**, **`mean_recall = 0.4203`** (`11/15` unseen sites `J_cal <= 0.123`: `rfc_9112_http11 0.030`, `fastapi_tutorial 0.046`, `kernel_cfs 0.061`, `mdn_web_workers 0.076`, `sqlite_wal 0.086`, `sveltekit_routing 0.097`, `rust_book_traits 0.097`, `llvm_passes 0.097`, `vitepress_routing 0.101`, `nginx_load_bal 0.109`, `docusaurus_intro 0.123`; sole fault `reactrouter_start` `FLT = 1`).
- **Retired `Holdout_5` Post-Cure (`15` sites):** **`J_cal = 0.5442`** (down from `1.2731`), **`J_legacy = 0.9442`**, **`15/15` fault-free** (`htmx_docs FLT: 3 -> 0`), **`15/15` `occ_clean`**, `0/15 SIL_BLK`, `0/15 HYD_COL`, `mean_recall = 0.3984`, `p10(dynamic_native_ratio) = 0.993491` (`tailwind_flex J_cal = 0.058`, `nextjs_layouts J_cal = 0.112`).
- **75 Dev Sub-Pages (`Blind-15`, `Holdout_2`, `Holdout_3`, `Holdout_4`, `Holdout_5`):** `0/75 SIL_BLK`, `0/75 HYD_COL` (`Blind-15` `J_cal = 1.0931` `14/15`; `Holdout_2` `J_cal = 1.8636` `13/15`; `Holdout_3` `J_cal = 1.4297` `14/15`; `Holdout_4` `J_cal = 1.0391` `14/15`; `Holdout_5` `J_cal = 0.5442` `15/15`).

| Site / Suite | `v0.0.2.10` Verified Result | Visual / Functional Notes |
| :--- | :--- | :--- |
| `Holdout_6` (15 single-shot unseen) | `J_cal = 1.1408`, `J_legacy = 1.3408`, `14/15` fault-free | `15/15 occ_clean`, `0/15 SIL_BLK`, `0/15 HYD_COL`, `mean_recall = 0.4203` |
| `Holdout_5` post-cure (15 sites) | `J_cal = 0.5442`, `J_legacy = 0.9442`, `15/15` fault-free | `htmx_docs FLT: 3 -> 0`, `tailwind_flex 0.058`, `nextjs_layouts 0.112` |
| `Blind-15` + `H2` + `H3` + `H4` (60 sub-pages) | `0/60 SIL_BLK`, `0/60 HYD_COL` | `Blind-15 1.0931`, `H2 1.8636`, `H3 1.4297`, `H4 1.0391` |
| `es2022_diff_oracle` + Formal + Perf | `559/559` release tests, `274/274` V8, `147` Lean theorems | `RegVm::exec_frame = 48 B`, `v007 p99 = 3.08 ms`, `0` files `>= 40,960 B`, `ripwire 0/0` |

## Honest Remaining Frontier for `v0.0.2.11 -> v0.0.3` (Historical)

1. **Unseen Edge Cases & Body Layout Coverage:** `reactrouter_start` constructor edge (`FLT = 1`), `htmx_docs` sparse body layout below header (`rec = 0.028`), and `sveltekit_routing` inline-code spacing / dark header icon polish remain queued for `v0.0.2.11`.
2. **Anti-Bot Gates & Post-`v0.0.2.x` Scope:** Cloudflare Turnstile challenges are never bypassed. CSS subgrid, WebGL/WebGPU, WebRTC, and ServiceWorker/IndexedDB remain post-`v0.0.2.x` milestones.

## What's New in `v0.0.2.9` (Historical)

- **ECMA-262 & WebIDL Conformance Fixes (`src/vm/`, `src/compiler/`, `src/webapi/`):**
  - Added `prepare_call_frame` stack-growth register clearing (`reg_base..old_len` initialized to `undefined`), Annex B.3.3 block-level `FuncDecl` hoisting alongside strict-mode block scoping (`AB01..AB05`), and unified `Element.constructor` / `Document.constructor` WebIDL descriptor resolution.
  - Hardened template-literal lexing and TypeScript type stripping (`src/compiler/reg_lex.rs`, `src/compiler/ts_strip.rs`), `PrimordialCore` prototype immutability guards (`tests/v0029_primordial_guard_laws.rs`), and dynamic work-weighted `UseCounter` semantic checks (`tests/v0029_antinop_boundary_laws.rs`).
  - Kept `RegVm::exec_frame` compact at **`64 B`** (`enter_exec_frame = 56 B`, `exec_frame_inner = 48 B`), `v007_dom_setter_perf_laws` at **`p99 = 2.88 ms`** (`p50 = 2.22 ms`, `< 5.0 ms`, `heap/string delta = 0`), and `v007_layout_60fps_laws` at **`p99 = 0.406 ms`** (`p50 = 0.287 ms`) while reaching **`274/274`** strict live Node/V8 ES2022 differential parity (`0` regressions).
- **CSS3, SVG & Sub-`40 KiB` Codebase Modularization (`src/css/`, `src/render/`, `src/`):**
  - Improved inline `<code>` surface contrast, CSS `calc()` / Media Queries / cascade / box-model handling, float shelf and grid/flex layout, and SVG path / `text-anchor` rendering (`tests/v0029_visual_polish_laws.rs`).
  - Modularized `src/browser/agent_dom/`, `src/compiler/reg_compiler/`, `src/vm/reg_intrinsics/`, and `src/vm/reg_vm_ops/` so **`0` Rust files under `src/` are `>= 40,960 B`** (`ripwire 0/0`, `0` `unsafe` in `src/`, `W^X` `GNU_STACK RW` with `0` `RWE` segments).
- **129 Formal Lean 4.36.0 Theorems (`proofs/`):**
  - Expanded machine-checked Init-only Lean 4.36.0 theorems to **`129`** (`30` in `proofs/BlindBrowserKernelLaws.lean` + `99` in `proofs/BlindBrowserSeamConfluence.lean`) covering primordial prototype immutability, trap absorption, catchable unwind, and host-boundary commutativity with zero external imports and zero `sorry`/`axiom`/`native_decide`.

## Verified `v0.0.2.9` Top-25, Blind-15 & Holdout Visual Scorecard (Historical)

Verified across `54` `blindbrowser` release test binaries + `120/120` `cosmic_bridge` release tests (`0` warnings in `blindbrowser`/`cosmic_bridge`), **`274/274` strict live Node/V8 ES2022 parity (`0` regressions)**, `129` Lean 4.36.0 proofs, `0` files `>= 40,960 B`, `ripwire 0/0` (`0` duplicate code groups, `0` lint findings), `0` external crates (`Cargo.lock "source =" == 0`), and calibrated `1280x720` live HTTPS visual comparison against Chromium 144:

- **15-Site Single-Shot Unsealed Holdout (`Holdout_5`):** `J_cal = 1.2731`, `J_legacy = 1.6731`, **`14/15` fault-free**, **`15/15` `occ_clean`**, **`0/15` silent blanks (`SIL_BLK`)**, **`0/15` hydration collapses (`HYD_COL`)**, `mean_recall = 0.3427` (`13/15` unseen sites `J_cal < 0.88`, including `go_effective 0.027`, `rfc_9113_http2 0.031`, `man7_epoll 0.033`, `zig_overview 0.041`, `wiki_paxos 0.061`, `tailwind_flex 0.245`, `arxiv_gpt3 0.254`, `nextjs_layouts 0.545`, `mdn_promise 0.555`; `1/15` fault site `htmx_docs` `FLT = 3`).
- **60 Dev Sub-Pages (`Blind-15`, `Holdout_2`, `Holdout_3`, `Holdout_4` post-cure):** **`0/60` `SIL_BLK`**, **`0/60` `HYD_COL`** (`Blind-15`: `J_cal = 1.0886`, `14/15` fault-free, `15/15` `occ_clean`; `Holdout_2`: `J_cal = 1.8427`, `13/15` fault-free, `14/15` `occ_clean`; `Holdout_3`: `J_cal = 1.4293`, `14/15` fault-free, `15/15` `occ_clean`; `Holdout_4` post-cure: `J_cal = 1.0984`, `14/15` fault-free, `15/15` `occ_clean`).
- **Top-25 Reachable (`23/25`):** `J_cal_reachable = 1.6726` (`J_legacy_reachable = 2.0639`), `21/23` fault-free, `22/23` `occ_clean`.

| Site / Suite | `v0.0.2.9` Verified Result | Visual / Functional Notes |
| :--- | :--- | :--- |
| `Holdout_5` (15 single-shot unseen) | `J_cal = 1.2731`, `J_legacy = 1.6731`, `14/15` fault-free | `15/15` `occ_clean`, `0/15` `SIL_BLK`, `0/15` `HYD_COL`, `mean_recall = 0.3427` |
| `Blind-15` + `H2` + `H3` + `H4` (60 sub-pages) | `0/60` `SIL_BLK`, `0/60` `HYD_COL` | `H4` `J_cal: 2.1255 -> 1.0984`, `ts_narrowing` `0.059` (`FLT=0`), `hackage_aeson` `0.349` (`FLT=0`) |
| `Top-25` Reachable (`23/25`) | `J_cal = 1.6726`, `21/23` fault-free, `22/23` `occ_clean` | `youtube_home` `J_cal = 0.100` (`FLT=0`), `youtube_search` `FLT=0` |
| `es2022_diff_oracle` + Formal + Perf | `274/274` V8 parity, `129` Lean 4.36.0 theorems | `RegVm::exec_frame = 64 B`, `p99 = 2.88 ms`, `0` files `>= 40,960 B`, `ripwire 0/0` |

## Honest Remaining Frontier for `v0.0.2.10 -> v0.0.3` (Historical)

1. **Unseen Edge Cases & Responsive Grid Refinement:** Remaining JS edges on `Holdout_5` (`htmx_docs` `defineExtension` / constructor fault) and Tailwind v4 / Next.js responsive `@layer` grid stacking in single-column flow remain queued for `v0.0.2.10`.
2. **Anti-Bot Gates & Post-`v0.0.2.x` Scope:** Cloudflare Turnstile challenges are never bypassed. CSS subgrid, WebGL/WebGPU, WebRTC, and ServiceWorker/IndexedDB remain post-`v0.0.2.x` milestones.

## What's New in `v0.0.2.8` (Historical)

- **Unified Multi-Document `DomArena`, Strict XML 1.0 & WebIDL Interface Carrier Split (`src/dom/`, `src/webapi/`, `src/vm/`):**
  - Introduced unified `DomArena` (`src/dom/dom_arena.rs`, `DocId`/`DomRef`) and strict XML 1.0 parser alongside declarative `WEBIDL_DAG` inheritance (`src/webapi/webidl_table.rs`), closing `Document` vs `DocumentFragment` vs `Element` tearoff boundaries and preserving `<template>.content` and `ownerDocument` provenance across `DOMParser`, `createHTMLDocument`, `innerHTML`, and `cloneNode`.
  - Added ECMA-402 `Intl.Collator`, `Intl.RelativeTimeFormat`, and `Intl.Locale` (`src/webapi/webapi_intl_extra.rs`), retired `webapi_dom_query.rs`, and modularized `src/vm/reg_vm/`, `src/vm/reg_intrinsics_std/`, and `src/vm/reg_intrinsics_val/` into sub-`40 KiB` files (`ripwire 0/0`).
- **CSS 2.1 Float Shelf, Visibility Inheritance & `ZeroRun V2` Hot-Path Dispatch (`src/css/`, `src/render/`, `src/vm/`):**
  - Added CSS 2.1 float shelf geometry and BFC containment (`src/css/float_shelf.rs`), `visibility` inheritance fixes, SVG rasterization updates (`src/render/svg_raster.rs`), and an opt-in zero-production-overhead `UseCounter` (`src/vm/use_counter.rs`).
  - Kept `RegVm::exec_frame` compact (`<= 72 B` frame, `exec_frame_inner <= 120 B`) and `v007_dom_setter_perf_laws` at `p99 = 3.11 ms` (`< 5.0 ms`) while holding `258/258` strict live Node/V8 ES2022 differential parity (`0` regressions).
- **104 Formal Lean 4.36.0 Theorems (`proofs/`):**
  - Expanded machine-checked Init-only Lean 4.36.0 theorems to **`104`** (`30` in `proofs/BlindBrowserKernelLaws.lean` + `74` in `proofs/BlindBrowserSeamConfluence.lean`) with zero external imports and zero `sorry`/`axiom`/`native_decide`.

## Verified `v0.0.2.8` Top-25, Blind-15 & Holdout Visual Scorecard (Historical)

Verified across `365/365` `blindbrowser` release tests (`0` warnings) + `120/120` `cosmic_bridge` release tests (`0` warnings) = **`485/485` release tests**, **`258/258` strict live Node/V8 ES2022 parity (`0` regressions)**, `104` Lean 4.36.0 proofs, `ripwire 0/0` (`0` duplicate code groups, `0` lint findings), `0` external crates (`Cargo.lock "source =" == 0`), and calibrated `1280x720` live HTTPS visual comparison against Chromium 144:

- **15-Site Blind Sub-Pages (`Blind-15`):** `J_legacy = 1.4141` (**`-50.5%`** vs `v0.0.2.7`), `J_cal = 1.1141` (**`-56.5%`** vs `v0.0.2.7`), `15/15` `occ_clean`, `0/15` silent blanks (`SIL_BLK`), `0/15` hydration collapses (`HYD_COL`).
- **15-Site Unseen Holdout (`Holdout_2`):** `J_legacy = 2.0517` (**`-46.0%`** vs `v0.0.2.7`), `J_cal = 1.8517` (**`-48.6%`** vs `v0.0.2.7`), `14/15` `occ_clean`, `0/15 SIL_BLK`, `0/15 HYD_COL`.
- **15-Site Single-Shot Unsealed Holdout (`Holdout_3`):** `J_legacy = 3.4902`, `J_cal = 3.4902`, **`15/15` (`100%`) `occ_clean`**, `0/15 SIL_BLK`, `0/15 HYD_COL`, `11/15` fault-free.
- **Top-25 Reachable (`23/25`):** `J_legacy_reachable = 2.0318`, `J_cal_reachable = 1.6405`, `21/23` fault-free, `21/23` `occ_clean`.

| Site / Suite | `v0.0.2.8` Verified Result | Visual / Functional Notes |
| :--- | :--- | :--- |
| `Blind-15` (15 sub-pages) | `J_cal = 1.1141` (`-56.5%` vs `v0.0.2.7`), `15/15` `occ_clean` | `0/15` silent blanks, `0/15` hydration collapses, `14/15` fault-free |
| `Holdout_2` (15 unseen sites) | `J_cal = 1.8517` (`-48.6%` vs `v0.0.2.7`), `14/15` `occ_clean` | `0/15 SIL_BLK`, `0/15 HYD_COL`, `13/15` fault-free |
| `Holdout_3` (15 single-shot unseen) | `J_cal = 3.4902`, `15/15` `occ_clean`, `0/15 SIL_BLK` | `csswg_flexbox` (`J=0.035`), `pkg_go_json` (`J=0.040`), `rust_std_vec` (`J=0.041`), `lit_components` (`J=0.100`) |
| `es2022_diff_oracle` + Formal | `258/258` V8 parity, `104` Lean 4.36.0 theorems, `<= 72 B` `exec_frame` | `485/485` release tests (`365/365` `blindbrowser` + `120/120` `cosmic_bridge`), `ripwire 0/0` |

## Honest Remaining Frontier for `v0.0.2.9 -> v0.0.3` (Historical)

1. **Unseen Site & Micro-Visual Polish:** Remaining non-security JS edges on `Holdout_3` (`angular_components` template literal parse, `kernel_proc_doc` array length/`noConflict`) plus minor inline `<code>` surface contrast and SVG text-anchor overhang polish remain queued for `v0.0.2.9`.
2. **Anti-Bot Gates & Post-`v0.0.2.x` Scope:** Cloudflare Turnstile challenges are never bypassed. CSS subgrid, WebGL/WebGPU, WebRTC, and ServiceWorker/IndexedDB remain post-`v0.0.2.x` milestones.

## What's New in `v0.0.2.7` (Historical)

- **Iterative Detached `CallFrame` Stack & `ZeroRun V2` Runtime (`src/vm/`):**
  - Replaced recursive Rust VM call frames with an iterative detached `CallFrame` stack (`src/vm/reg_vm_call/`), shrinking `RegVm::exec_frame` stack usage to **`120 B`** (down from `680 B`) while keeping `depth = 2048` recursion green and trapping `depth = 5000` with `CallDepthExceeded`.
  - Added `RegOp::Await` microtask drain guards and full Unicode `String.prototype.toLocaleLowerCase` / `toLocaleUpperCase` handling while holding `258/258` strict live Node/V8 ES2022 differential parity (`0` regressions).
- **Post-Canonical Egress, WHATWG HTML5 Implicit `<head>` Close & 5-Family WebIDL Mixins (`src/browser/`, `src/dom/`, `src/webapi/`):**
  - Introduced `CanonicalHttpUrl` (`src/browser/canonical_url.rs`) to enforce RFC 3986 post-canonical egress URL checks across navigation, redirects, and fetch boundaries.
  - Added WHATWG HTML5 tree-builder implicit `<head>` closing before body-level content (`src/dom/html5_tree.rs`) and full 5-family WebIDL DOM mixins (`ParentNode`, `ChildNode`, `NonDocumentTypeChildNode`, `Slotable`, `ElementCSSInlineStyle`), modularizing `src/vm/reg_vm_call/`, `src/vm/reg_vm_ic/`, and `src/webapi/` into focused sub-`40 KiB` files (`ripwire 0/0`).
- **77 Formal Lean 4.36.0 Proofs & Monotonic Headless Budget (`proofs/`, `cosmic_bridge`):**
  - Expanded machine-checked Init-only Lean 4.36.0 theorems to **`77`** (`30` in `proofs/BlindBrowserKernelLaws.lean` + `47` in `proofs/BlindBrowserSeamConfluence.lean`) with zero external imports, zero `sorry`/`axiom`/`native_decide`, and monotonic `<= 22s` headless wall-time bounding in `cosmic_bridge`.

## Verified `v0.0.2.7` Top-25 Live Visual & Test Scorecard (Historical)

Verified across `331/331` `blindbrowser` release tests (`0` warnings) + `120/120` `cosmic_bridge` release tests (`0` warnings in `cosmic_bridge`) = **`451/451` release tests**, **`258/258` strict live Node/V8 ES2022 parity (`0` regressions)**, `77` Lean 4.36.0 proofs, `ripwire 0/0` (`0` duplicate code groups, `0` lint findings), `0` external crates (`Cargo.lock "source =" == 0`), and calibrated Top-25 `1280x720` live HTTPS visual comparison against Chromium 144:

- **Top-25 Reachable Aggregate:** `J_legacy = 1.7027` (**`-50.6%`** vs `v0.0.2.5`, `-11.6%` vs `v0.0.2.6`), `reach_fault_free = 22/23`.
- **15-Site Blind Sub-Pages (`Blind-15`):** `J_cal = 2.5596` (**`-60.3%`** vs `v0.0.2.5`, `-26.0%` vs `v0.0.2.6`), `0/15` silent blanks (`SIL_BLK`).
- **15-Site Unseen Holdout (`Holdout_2`):** `J_legacy = 3.8006`, `J_cal = 3.6006`, `11/15` fault-free, `0/15` silent blanks (`SIL_BLK`), `0/15` hydration collapses (`HYD_COL`).

| Site / Suite | `v0.0.2.7` Verified Result | Visual / Functional Notes |
| :--- | :--- | :--- |
| Top-25 Reachable | `J_legacy = 1.7027` (`-50.6%` vs `v0.0.2.5`), `22/23` fault-free | Broad SPA convergence with `0` timeouts under monotonic headless budget |
| `github_repo` | `J_legacy = 0.071`, `4,240` paint cmds, `2,101` text runs, `0` faults | Full live repository header and file tree rendering |
| `csswg_grid` (Blind-15) | `J = 0.030`, `8,001` text runs, `0/15` silent blanks | Clean CSS Grid specification layout on blind sub-page |
| `Holdout_2` (15 unseen sites) | `J_cal = 3.6006`, `0/15 SIL_BLK`, `0/15 HYD_COL` | First-shot blind generalization across 15 deep sub-pages |
| `es2022_diff_oracle` + Formal | `258/258` V8 parity, `77` Lean 4.36.0 theorems, `120 B` `exec_frame` | `451/451` total release tests (`331/331` `blindbrowser` + `120/120` `cosmic_bridge`), `ripwire 0/0` |

## Honest Remaining Frontier for `v0.0.2.8 -> v0.0.3` (Historical)

1. **Deep Hydration Edge Cases:** Remaining late async hydration edge cases (such as `github_serde_pr` `HYD_COL` in `Blind-15`) and complex dynamic media frames remain active improvement areas.
2. **Anti-Bot Gates & Post-`v0.0.2.x` Scope:** Cloudflare Turnstile challenges are never bypassed. CSS subgrid, WebGL/WebGPU, WebRTC, and ServiceWorker/IndexedDB remain post-`v0.0.2.x` milestones.

## What's New in `v0.0.2.6` (Historical)

- **ECMAScript Generators & Tight VM Stack Frame (`src/compiler/`, `src/vm/`):**
  - Implemented ES2015 generator functions (`function*`, `yield`, `yield*`, `.next()`, `.return()`, `.throw()`, and generator prototype/constructor checks) across the register compiler and `ZeroRun V2` VM.
  - Preserved compact stack safety (`RegVm::exec_frame` frame size `680 B <= 800 B` in release builds) alongside `258/258` strict live Node/V8 ES2022 differential parity (`0` regressions).
- **WHATWG `DOMParser`, DOM Prototype Accessors & `Element.setAttributeNS` (`src/webapi/`, `src/dom/`):**
  - Added full WHATWG `DOMParser.prototype.parseFromString()` (`text/html` HTML5 tree synthesis + XML 1.0), detached DOM CSS selector/property dispatch (`src/webapi/webapi_dom_parser.rs`, `src/webapi/webapi_dom_proto.rs`), `ParentNode` mixins, and `Element.setAttributeNS`.
  - Unlocked live SPA rendering on `crates.io` (`223` paint commands, `214` text runs, `0` load faults) and `archive.org`.
- **Lean 4.36.0 Formal Kernel Proofs & Modular CSS Pipeline (`proofs/`, `src/css/`):**
  - Added `55` machine-checked Init-only Lean 4.36.0 kernel and seam-confluence theorems (`proofs/BlindBrowserKernelLaws.lean` `30` theorems + `proofs/BlindBrowserSeamConfluence.lean` `25` theorems) with zero external imports and zero `sorry`/`axiom`/`native_decide`.
  - Refactored `src/css/` into focused submodules (`apply_v2/`, `measure/`, `values/`) with `0` duplicate code groups and `0` static lint findings (`ripwire 0/0`).

## Verified `v0.0.2.6` Top-25 Live Visual & Test Scorecard (Historical)

Verified across `313/313` `blindbrowser` release tests (`0` warnings) + `119/119` `cosmic_bridge` release tests (`0` warnings in `cosmic_bridge`) = **`432/432` release tests**, **`258/258` strict live Node/V8 ES2022 parity (`0` regressions)**, `55` Lean 4.36.0 proofs, `0` external crates (`Cargo.lock "source =" == 0`), and calibrated Top-25 `1280x720` live HTTPS visual comparison against Chromium 144:

- **Top-25 Reachable Aggregate:** `J_legacy_reachable = 1.9253` (**`-44.1%`** vs `v0.0.2.5`), `reach_fault_free = 22/23`.
- **15-Site Blind Sub-Page Benchmark:** `J_cal`: `6.4444 -> 3.4613` (**`-46.3%`**).

| Site / Suite | `v0.0.2.6` Verified Result | Visual / Functional Notes |
| :--- | :--- | :--- |
| Top-25 Reachable | `J_legacy = 1.9253` (`-44.1%`), `22/23` fault-free | Broad SPA convergence across modern frameworks with zero external dependencies |
| 15-Site Blind Sub-Pages | `J_cal: 6.4444 -> 3.4613` (`-46.3%`) | Sub-page generalization verified without site-specific rules |
| `crates_io` | `223` paint cmds, `214` text runs, `0` load faults | Live Ember.js SPA hydration, header controls, counters, and crate listings |
| `archive_org` | Live rendering verified | Recovered via WHATWG `DOMParser` & DOM prototype accessors |
| `es2022_diff_oracle` + Formal | `258/258` V8 parity, `55` Lean 4.36.0 theorems | `432/432` total release tests (`313/313` `blindbrowser` + `119/119` `cosmic_bridge`), `0` warnings |

## Honest Remaining Frontier for `v0.0.2.7 -> v0.0.3`

1. **Lazy Media & Deep Hydration:** Deferred `IntersectionObserver` thumbnails and late async media frames remain active improvement areas for `v0.0.2.7`.
2. **Anti-Bot Gates & Post-`v0.0.2.x` Scope:** Cloudflare Turnstile challenges are never bypassed. CSS subgrid, WebGL/WebGPU, WebRTC, and ServiceWorker/IndexedDB remain post-`v0.0.2.x` milestones.

## What's New in `v0.0.2.5` (Historical)

- **CSS3 Cascade, Grid Level 1 & SSOT Integration (`src/css/`, `src/webapi/`, `src/host_env.rs`):**
  - Added dynamic `:root` `rem` propagation during cascade resolution, CSS Grid Level 1 Section 11.5 Maximize Tracks + `[named-line]` track-list parsing + `display: contents` flat-tree flattening (`mdn` 3-column desktop prose layout restored, `3.1x` above-fold text recall `0.144 -> 0.448`).
  - Wired `CSS.supports()` directly to the live CSS property applicator (`css_supports_declaration`) instead of a stub lookup table, and unified `HostEnv` / `DecoderCaps` single-source-of-truth configuration across `blindbrowser` and `cosmic_bridge`.
- **WebAPI Truthfulness, WHATWG Fetch & MediaSource (`src/webapi/`):**
  - Removed unbacked WebAPI stubs (`WritableStream`, `TransformStream`, `CompressionStream`, `DecompressionStream`, `TextEncoderStream`, `TextDecoderStream`, `OffscreenCanvas`, `FontFace`, `WebSocket`) so feature-detection checks observe honest `undefined` instead of hollow shims.
  - Implemented WHATWG `Request` internal slots, `data:` URL `fetch()` decoding, and `MediaSource` `sourceopen` lifecycle wiring.
- **ZeroRun V2 VM, TypeScript Stripping & GC Stability (`src/vm/`, `src/compiler/`):**
  - Fixed `Array.prototype` higher-order `thisArg` binding, bounded `{min,max}` `RegExp` quantifier matching, and `ts_strip` `let:` object-key preservation.
  - Added high-occupancy GC exponential cooldown backoff (`src/vm/reg_gc.rs`) with `BROWSER_MAX_HEAP_OBJECTS = 524_288`, eliminating high-occupancy GC livelock on Polymer/YouTube hydration while keeping `RegVm::exec_frame` at `776 B` on a default `2 MiB` stack.

## Verified `v0.0.2.5` Top-25 Live Visual & Test Scorecard (Historical)

Verified across `266/266` `blindbrowser` release tests (`0` warnings) + `115/115` `cosmic_bridge` release tests (`0` warnings in `cosmic_bridge`) = **`381/381` release tests**, **`258/258` strict live Node/V8 ES2022 parity (`0` regressions)**, `0` external crates (`Cargo.lock "source =" == 0`), and calibrated Top-25 `1280x720` live HTTPS visual comparison against Chromium 144:

- **Top-25 Aggregate:** `J_mean_all`: **`3.5160 -> 3.4983`**, `J_mean_reachable`: **`3.4635 -> 3.4462`**, `21/25` fault-free (`19/23` reachable).

| Site / Suite | `v0.0.2.5` Verified Result | Visual / Functional Notes |
| :--- | :--- | :--- |
| `mdn` | `3.1x` prose recall (`0.144 -> 0.448`) | Full 3-column desktop article layout via CSS Grid Sec 11.5 Maximize Tracks + `display: contents` |
| `youtube_home` | `J=1.599`, `FLT=0`, `PAINT=126`, `REC=0.232` | Clean header SVG icons, vertically centered `16px` muted `Search` placeholder, clean `"Sign in"` pill |
| `youtube_search` | `J=2.717`, `FLT=0`, `PAINT=283`, `REC=0.492` | Search filter chips, video cards, and Shorts shelf hydrated cleanly without GC stall |
| `es2022_diff_oracle` + Suites | `258/258` V8 parity (`0` regressions) | `381/381` total release tests (`266/266` `blindbrowser` + `115/115` `cosmic_bridge`), `0` warnings |

## What's New in `v0.0.2.4` (Historical)

- **Register VM & Compiler Architecture (`src/vm/`, `src/compiler/`):**
  - Consolidated bytecode opcode metadata into a single canonical `REG_OP_META: [OpMeta; 96]` operator table (`src/vm/reg_bytecode.rs`) and replaced quadratic hidden-class copying with a parent-linked `Shape` transition tree (`O(K)` vs `O(K^2)`).
  - Introduced a 64-byte-aligned 4-entry inline polymorphic `PropIc` borrowed by reference in `exec_frame`, keeping 1024-deep recursion safe on a default `2 MiB` thread with `~368 KiB` of stack headroom (`800 B` `exec_frame` + `528 B` `exec_slow_op` + `352 B` `call_word_inner` = `1,680 B/frame`).
  - Added allocation-site presizing (`AllocSiteFeedback`), contiguous overlapping `value_stack` + `upval_root_stack` (retiring per-frame GC `Vec` copies), and a zero-cost `VmProbe` instrumentation hook.
  - Wired `import.meta.url` (`LoadSpec(5)`) with zero-alloc `Copy` `Option<u32>` microtask module-base capture, direct operand copy-forwarding, fine-grained `captured_regs`, primitive `Int` constant folding, static `TryRange` sidetable metadata in `src/compiler/reg_opt.rs`, ES2022 class `static { ... }` blocks, and lexical `let`/`const` forward-capture predeclaration (`for_each_lexical_binding`).
- **Visual Pipeline, Headless Async Drain & Airlock Isolation (`src/css/`, `src/render/`, `cosmic_bridge`):**
  - Added SVG 1.1/2 `preserveAspectRatio` (`xMidYMid meet` default, `none`, and `slice` viewport clipping -- producing a crisp, unstretched BBC `NEWS` wordmark).
  - Added CSS Grid `grid-template`, `grid-template-areas`, `grid-area`, `minmax(...)`, and `min-content` track sizing.
  - Replaced polling waits with `Condvar`-driven headless async drain (`youtube_search` `J: 5.326 -> 1.290`, `TEXT=200`, `IMG=2`, `FLT=0`), added deterministic offline `--record-r3` / `--replay-r3` airlock trace replay, and landed the `OriginKey` + `SiteIsolationTable` per-origin isolation foundation.

## Verified `v0.0.2.4` Top-25 Live Visual & Test Scorecard

Verified across `244/244` `blindbrowser` release tests (`0` warnings across `34` test runners) + `107/107` `cosmic_bridge` release tests (`0` warnings in `cosmic_bridge`) = **`351/351` release tests**, **`258/258` strict live Node/V8 ES2022 parity (`0` regressions)**, `0` external crates (`Cargo.lock "source =" == 0`), and calibrated Top-25 `1280x720` live HTTPS visual comparison against Chromium 144:

- **Top-25 Aggregate:** `J_mean_all`: **`3.6563 -> 3.5160`**, `J_mean_reachable`: **`3.6160 -> 3.4635`**, total wall time **`-22%`** (`28.25 s -> 21.95 s`), and deterministic offline `--replay-r3` (`0` sockets).
- **ZeroRun V2 Perf Laws:** `v007_dom_setter_perf_laws p99 = 3.03 ms` (`< 5.0 ms`), `v007_layout_60fps_laws p99 = 0.315 ms` (`< 2.0 ms`).

| Site / Suite | `v0.0.2.4` Verified Result | Visual / Functional Notes |
| :--- | :--- | :--- |
| `youtube_search` | `J: 5.326 -> 1.290`, `TEXT=200`, `IMG=2`, `FLT=0` | `Condvar`-driven headless async drain hydrates live `rust` search filter pills and video cards |
| `bbc` | Crisp unstretched `NEWS` wordmark, `FLT=2` | SVG `preserveAspectRatio` (`xMidYMid meet`) eliminates horizontal logo stretching |
| `es2022_diff_oracle` + Perf | `258/258` V8 parity (`0` regressions) | `351/351` total release tests (`244/244` `blindbrowser` across `34` runners + `107/107` `cosmic_bridge`), `0` warnings |

## Honest Remaining Gaps for `v0.0.2.5 -> v0.0.3`

1. **`mdn` Grid Track Narrowing:** `mdn` exhibits a narrowed article prose column under `min-content` grid track interaction (`FLT=1`).
2. **Remaining Live JS Faults:** `github_repo` (`2` remaining JS faults), `bbc` (`2` faults), and `crates_io` (`FLT=23`) / `archive_org` (`PAINT=2`).
3. **`wikipedia_rust` Viewport Breakpoint:** At `1280x720` with the browser sidebar open, `viewport_w=1108px < 1120px` triggers the stacked Vector-2022 TOC breakpoint.
4. **VM Stack Frame Cold-Path Outlining:** `exec_frame` sits at `800 B/frame`; outlining remaining cold trap-formatting paths to `#[cold] #[inline(never)]` helpers for sub-`512 B` frames is queued for `v0.0.2.5`.
5. **Anti-Bot Gates & Post-`v0.0.2.x` Scope:** Cloudflare Turnstile challenges are never bypassed. CSS subgrid, WebGL/WebGPU, WebRTC, and ServiceWorker/IndexedDB remain post-`v0.0.2.x` milestones.

## What's New in `v0.0.2.3` (Historical)

- **W^X Bytecode Optimization, ES Module Graph & ECMA-262 Completeness:**
  - Added a `382`-LOC dominator-CFG scoped Global Value Numbering (GVN) optimizer (`src/compiler/reg_opt.rs`) over register bytecode without emitting executable memory.
  - Wired ECMA-262 dynamic `import(specifier)` Promises, `<script type="module">`, `<script type="importmap">`, and `<script nomodule>` into the browser module loader (`src/browser/module_loader.rs`), plus object-literal `{ __proto__: null/user/[] }` while preserving strict prototype-pollution defense (`JsTrap::PrototypePollutionBlocked`), `Date.prototype.set*` mutators, and Annex B `escape`/`unescape`.
- **HTML5/CSS2.1/CSS3 Layout, SVG & Frame Settler Pipeline:**
  - Implemented HTML5 UA stylesheet defaults, fail-closed Media Queries Level 4 range syntax and `calc()` inside `@media`, CSS 2.1 Section 10.5 percentage height resolution, CSS 2.1 Inline Formatting Context (IFC) horizontal flow, Flexbox Section 4.5 `O(N)` memoized min-content sizing, `InlineBlock` and `<table>` shrink-to-fit sizing, and `overflow: hidden` narrow clipping.
  - Added an `EffectEpoch` frame settler (`src/browser/agent_dom.rs`) coordinating closed-loop `IntersectionObserver`, `ResizeObserver`, and `matchMedia` listeners across layout/paint epochs.
  - Replaced legacy SVG fill paths with a unified `NonZero` / `EvenOdd` scanline rasterizer (`rasterize_svg_rgba` in `src/render/svg_raster.rs`).
- **AEAD TLS 1.2 Fallback & RFC 8446 Downgrade Protection (`cosmic_bridge`):**
  - Added AEAD-only TLS 1.2 fallback (`ECDHE_RSA` / `ECDHE_ECDSA` with AES-GCM / ChaCha20-Poly1305) enforcing RFC 8446 Section 4.1.3 ServerHello random downgrade sentinel protection, honest Firefox/BlindBrowser `User-Agent` negotiation, and HTML `&amp;` stylesheet URL decoding (fixing Craigslist TLS 1.2 `HTTP 200` and YouTube Home visual hydration).

## Verified `v0.0.2.3` Top-25 Live Visual & Test Scorecard

Verified across `228/228` `blindbrowser` release tests (`0` warnings across `31` test binaries) + `100/100` `cosmic_bridge` release tests (`0` warnings in `cosmic_bridge`) = **`328/328` release tests**, **`258/258` strict live Node/V8 ES2022 parity (`0` regressions)**, `0` external crates (`Cargo.lock "source =" == 0`), and calibrated Top-25 `1280x720` live HTTPS visual comparison against Chromium 144:

- **Top-25 Aggregate:** `J_mean_all`: **`4.9296 -> 3.6563`** (`J_mean_reachable = 3.6160`), **`21/25` fault-free** (`19/23` reachable sites with `FLT=0`).

| Site / Suite | `v0.0.2.3` Verified Result | Visual / Functional Notes |
| :--- | :--- | :--- |
| `wikipedia_rust` | `J=0.978`, `L1=0.053`, `FLT=0` | Vector-2022 layout recovered cleanly; dropdown menu no longer expands linearly above article |
| `github_repo` | `L1: 0.826 -> 0.059`, `J=10.291`, `FLT=2` | Modal backdrop overlay eliminated; repository header and tree chrome align with Chromium |
| `bbc` | `L1=0.489`, `PAINT=1,874`, `IMG=21`, `FLT=1` | Hollow SVG glyphs and horizontal sub-navigation restored cleanly |
| `rust_lang` | `J: 11.36 -> 1.99` (`1.991`), `FLT=0` | Navigation, typography, and grid cards restored without layout collapse |
| `w3c` | `J=0.037`, `L1=0.037`, `FLT=0` | Near-exact match against Chromium 144 |
| `arxiv` | `J: 10.08 -> 0.12` (`0.120`), `L1=0.120`, `FLT=0` | Full subject list and typography cleanly structured |
| `craigslist` | `J=3.022`, `L1=0.064`, `FLT=0` | TLS 1.2 AEAD fallback (`HTTP 200`) + HTML `&amp;` stylesheet decode working cleanly |
| `youtube_home` | `J=1.515`, `L1=0.015`, `FLT=0` | Clean YouTube Home shell (`Sign in` pill, search bar, `"Try searching to get started"`) |
| `blindlabs` | `J=1.559`, `L1=0.059`, `FLT=0` | Pixel-faithful obsidian layout (`PAINT=5,465`, `TEXT=2,904`) |
| `es2022_diff_oracle` + Perf | `258/258` V8 parity (`0` regressions) | `328/328` total release tests (`228/228` `blindbrowser` + `100/100` `cosmic_bridge`), `0` warnings |

## Honest Remaining Gaps for `v0.0.2.4 -> v0.0.3`

1. **`youtube_search` Hydration Timing:** Renders the clean YouTube Search shell (`FLT=0`, `J=5.326`) with `TEXT=0` (`PAINT=10`) inside the `2,562 ms` budget before async search results hydrate.
2. **`crates.io` & `archive.org`:** `crates.io` hits `23` JS faults (`J=14.910`) in its SvelteKit/Ember module runtime; `archive.org` loads an empty shell (`FLT=0`, `PAINT=2`, `J=6.921`).
3. **Remaining Live JS Faults:** `github_repo` (`2` remaining JS faults), `bbc` (`1` remaining JS fault), and `mdn` (`1` remaining JS fault, `J=11.815`).
4. **Anti-Bot Gates & Post-`v0.0.2.x` Scope:** Cloudflare Turnstile challenges (such as `stackoverflow`, `FLT=0`, `J=1.683`) are never bypassed. CSS subgrid, WebGL/WebGPU, WebRTC, and ServiceWorker/IndexedDB remain post-`v0.0.2.x` milestones.

## What's New in `v0.0.2.2`

- **CSS3 Visual Fidelity, Compositing Alpha & SVG `<use>` Rasterization:**
  - Implemented CSS3 `opacity` subtree alpha scaling (zero-opacity subtree culling and nested fractional alpha composition), CSS 2.1 `visibility: hidden` / `collapse` inheritance, signed CSS3 `transform` translation and viewport culling, CSS Flexbox `flex-shrink` / `flex-basis` proportioning, and alpha-blended `DrawImage` bitmap compositing in the X11/ARGB render pipeline.
  - Added SVG `<use>` symbol/template instancing and nested `<g transform>` coordinate rasterization in `svg_raster.rs`.
  - Added `--headless --screenshot <PATH>` PNG capture with `VISUAL_AUDIT` telemetry (`paint_cmds`, `text_runs`, `img_cmds`, `load_faults`, `wall_ms`, `screenshot_sha256`) for side-by-side verification against Chromium 144 at `1280x720`.
- **ECMA-262 ES Module Linking, Promise Adoption & Linear-Time GC/IC Scaling:**
  - Implemented ES module `import` / `export` opcodes (`RegVm::eval_module`, namespace objects, `export *`, default/named bindings, and module-level lexical isolation), Promise adoption / thenable unwrapping in `async` functions, own enumerable `Symbol` spread and `Object.assign` copying, `Fetch` `URL`/`Request` getter and `ToString` cycle guards, `HTMLElement.hidden` reflection, and `CustomElementRegistry.define` tear-off safety.
  - Eliminated quadratic accessor-table scanning in `reg_gc.rs` (`104x` GC speedup on dense accessor heaps) and stabilized `PropIc` inline-cache dispatch for linear scaling (`200,000` IC operations in `< 0.5 s`).

## Verified `v0.0.2.2` Dual-Mode Visual & Test Scorecard (Historical)

Verified across `206/206` `blindbrowser` release tests (`0` warnings across `28` test binaries, including `+8` `v0.0.2.2` CSS visual laws and `+8` `v0.0.2.2` SPA hydration laws) + `96/96` `cosmic_bridge` release tests = **`302/302` release tests**, **`258/258` strict live Node/V8 ES2022 parity (`0` regressions)**, and side-by-side `1280x720` PNG comparison against Chromium 144:

| Target / Suite | `v0.0.2.2` Verified Result | Visual / Functional Notes |
| :--- | :--- | :--- |
| `youtube_home` (Offline + Live HTTPS) | `paint_cmds=17` (off) / `34` (live), `load_faults=0` | Zero `#scrim` grey backdrops, zero closed white drawer strips, zero black ripple / `"Sign in"` boxes, clean right-edge `"Sign in"` pill + live blue avatar SVG, centered `"Try searching to get started"` copy |
| `youtube_search` (Offline + Live HTTPS) | `paint_cmds=232, text_runs=154` (off) / `168, 108` (live), `load_faults=0` | Search bar `"rust"`, active filter chips (`"All"`, `"Shorts"`, `"Unwatched"`, `"Videos"`, `"Recently uploaded"`, `"Live"`, `"Filters"`), and hydrated video cards aligned cleanly |
| `blindlabs.ai` (Offline + Live HTTPS) | `paint_cmds=5,282, text_runs=2,891, load_faults=0` | Near-pixel-identical parity with Chromium 144 (obsidian theme, single-row top nav with SVG icons, hero typography, ASCII dot-matrix artwork) |
| `news.ycombinator.com` (Offline) | `paint_cmds=541, text_runs=377, load_faults=0` | Clean numbered story list, scores, authors, and comment counts |
| `es2022_diff_oracle` + `ZeroRun V2` Perf | `258/258` V8 parity (`0` regressions), `104x` GC speedup | `v007_dom_setter_perf_laws` `p50=1.82ms p99=2.72ms`, `v007_layout_60fps_laws` `p50=0.179ms p99=0.582ms`, `RegVm::new(JsPolicy::default()).heap_len() == 0` |

## What's New in `v0.0.2.1`

- **CSP3 / W^X Policy Alignment & Lazy Branch Tolerance:**
  - Assignment to immutable `window["eval"]` inside `try/catch` now throws a catchable `EvalError` per CSP3/ECMA-262 expectations while uncaught `eval`/`Function`/`new Function`/`import(...)`/string `setTimeout` and prototype pollution (`__proto__`, `constructor.prototype`, `Reflect.setPrototypeOf`) still trap fail-closed (`JsTrap::DynamicCodeForbidden` / `JsTrap::PrototypePollutionBlocked`).
  - Lazy inner-function compilation defers dead/uncalled `eval`/`import` branches so production SPA bundles load cleanly while still trapping immediately if those branches are ever invoked.
- **O(N) Cyclic CSS `var()` Guard & CSS 2.1 Layout Fixes:**
  - Bounded `resolve_var_expr` with a forward cursor so cyclic CSS custom property chains (`var(--a) -> var(--b) -> var(--a)`) terminate in O(N) (`< 1 ms`) instead of exponential expansion.
  - Applied CSS 2.1 Sections 10.3.2/10.6.2 intrinsic `300x150` sizing for unsized replaced elements (`<img>`/`<video>`), percentage-height containment, and `<pre>` / `white-space: pre` inline layout fixes (eliminating `33.38M px` vertical runaway on Wikipedia and `3.72M px` runaway on GitHub).
- **ES2022 & WebIDL / Custom Elements / `<script type="module">` Hydration:**
  - Broadened `ZeroRun V2` ES2022 standard library parity (`Array`, `TypedArray`, `Promise`, class/private-field semantics, `WeakRef`), HTML5 custom elements / Shadow DOM (`adoptedStyleSheets`), and `<script type="module">` execution, enabling real YouTube search card hydration (`9` live video cards with `0` faults) and `3.1x` faster `blindlabs.ai` page load (`69.2 ms -> 22.0 ms`).

## Verified 9-Site Before (`v0.0.7`) vs After (`v0.0.2.1`) Scorecard

Measured under `JsPolicy::browser_default()` with `12` cooperative event-loop ticks on real saved multi-site captures (zero site-specific hacks):

| Site | BEFORE (`v0.0.7`) | AFTER (`v0.0.2.1`) | Delta / Verified Evidence |
| :--- | :--- | :--- | :--- |
| `yt_search` | `257` nodes, `0` imgs, `0` vids, `0` text_runs, `0` vis_chars, `720px`, `1` fault | `5,979` nodes, `36` imgs, `9` vids, `43` text_runs, `9` img_cmds, `534` vis_chars, `7,188px`, `0` faults | `23.3x` DOM hydration, `9` live video cards + thumbnails rendered |
| `yt_home` | `474` nodes, `0` imgs, `0` text_runs, `0` vis_chars, `3,010px`, `1` fault | `3,587` nodes, `4` imgs, `0` vids, `3` text_runs, `28` vis_chars, `720px`, `0` faults | `7.6x` DOM hydration, navigation shell (`"Search Skip navigation Sign in"`) clean |
| `wikipedia` | `33,383,310px` height, `21,734` fragmented runs, `14` img_cmds, `67,209` chars, `1` fault (`DynamicCodeForbidden`) | `104,966px` height, `6,113` clean runs, `19` img_cmds, `74,812` chars, `0` faults | `318x` height fix, zero fragmented letters, `+7,603` chars, `0` faults |
| `github` | `3,718,991px` height, `3,466` runs, `9` img_cmds, `10,379` chars, `0` exec, `0` faults | `18,601px` height, `708` runs, `9` img_cmds, `10,451` chars, `1` exec, `5` faults | `200x` height fix; `<script type="module">` now runs instead of skipping |
| `google_acct` | `704` nodes, `15` runs, `238` chars, `900px`, `524` fuel, `1` fault (`DynamicCodeForbidden`) | `718` nodes, `15` runs, `238` chars, `988px`, `24,751` fuel, `0` faults | `47x` deeper JS execution, `DynamicCodeForbidden` cleared cleanly |
| `reddit_old` | `189` nodes, `11` exec, `20` chars, `6` faults (`2x DynamicCodeForbidden` + `SML`) | `197` nodes, `18` exec, `20` chars, `2` faults (`0 DynamicCodeForbidden`) | All W^X false-positives cleared; `+7` scripts executed |
| `reddit_new` | `70` nodes, `0` chars, `720px`, `0` faults | `70` nodes, `0` chars, `720px`, `0` faults | Capture is an anti-bot interstitial shell (`0` CSS bytes) |
| `hn` | `6.6ms`, `1,147` nodes, `378` runs, `3,691` chars, `7,884px`, `0` faults | `5.9ms`, `1,147` nodes, `372` runs, `3,697` chars, `5,407px`, `0` faults | Faster load + tighter CSS 2.1 replaced-element layout |
| `blindlabs` | `69.2ms`, `6,397` nodes, `2,869` runs, `21,753` chars, `12,263px`, `0` faults | `22.0ms`, `6,056` nodes, `2,869` runs, `21,753` chars, `12,263px`, `0` faults | `3.1x` faster load; 60 FPS layout laws `4/4` PASS (`0.07s`) |

## Honest Remaining Gaps (Historical `v0.0.2.1` Baseline)

1. **`yt_home` Home Feed:** Hydrated the Polymer/Kevlar navigation shell (`3,587` nodes, `0` faults) while awaiting async home-feed script chunks.
2. **`yt_search` Frame Budget:** Rendered `9` live video cards with `0` faults at `25.5 s` (`3.38M` fuel across `38` scripts + `3.3 MB` CSS).
3. **`github` ES Module / Webpack Interop:** `<script type="module">` execution exposed `5` webpack `TypeError`s (`unknown method C on undefined/[object]`).
4. **`reddit_old` / `reddit_new` & Web Platform Scope:** `reddit_old` hit `2` `ALL_ELEMENTS.set` `TypeError`s on its interstitial and `reddit_new` served an anti-bot shell.

## Security & Architecture Invariants

- **Zero External Dependencies & Clean Module Layout:** `Cargo.lock` contains `0` third-party crates (`"source =" == 0`). `src/` is organized into `8` semantic domains (`constants/`, `compiler/`, `vm/`, `webapi/` across `34` modules, `dom/`, `css/`, `render/`, `browser/`) plus `js_policy.rs`, with `0` `#[path]` overrides.
- **Memory & W^X Safety:** `#![forbid(unsafe_code)]` crate-wide; `ZeroRun V2` (`vm/`) compiles scripts to pure-data register bytecode with zero JIT executable memory generation, eliminating JIT-spray and type-confusion RCE classes.
- **Fail-Closed Capability Airlocks:**
  - Dynamic code execution (`eval`, `Function`, `new Function`, dynamic `import(...)`, string `setTimeout`/`setInterval`) traps deterministically with `JsTrap::DynamicCodeForbidden`.
  - Prototype pollution (`__proto__`, `Object`/`Array`/`Element`/`Node`/`Comment`/`WebSocket` `.prototype` writes, `Reflect.setPrototypeOf`) traps with `JsTrap::PrototypePollutionBlocked`.
  - Per-script fuel isolation (`200,000` ticks default with zero-overhead cold-path `FuelExhaustTrace`), bounded mark-sweep GC (`HeapLimitExceeded = 0`), DOM node caps (`8,192`), SSRF airlocks, and egress policy guards (`JsTrap::EgressBlocked`).
- **HTML5 Tree Builder, Comments, Inert Scripts, Forms, SVG & Canvas2D (`src/dom/`, `src/render/`):**
  - Spec-aligned HTML5 entity decoding, `NodeKind::Comment(String)` (`nodeType === 8`) for streaming SSR hydration, inert `<script>` elements with isolated data-block `.textContent` (`application/json`, `application/ld+json`, `importmap`), 7-operator CSS attribute selectors (`[attr]`, `=`, `*=`, `^=`, `$=`, `~=`, `|=`), sandboxed inert `HTMLIFrameElement` via DOM APIs (while static HTML `<iframe>`, `<object>`, `<embed>`, `<applet>`, `<base>`, `<script>`, `on*`, `srcdoc`, and unsafe URL schemes remain stripped on `innerHTML`/HTML sanitization), plus pure-integer SVG and `Canvas2dContext` 2D drawing.
- **CSS Selectors, Cascade, Flexbox, Grid & Tables (`src/css/`):**
  - Indexed `RuleIndex` selector matching, specificity cascade, `MediaEnv` media queries, `Arc` copy-on-write custom properties, Shadow DOM flat-tree layout, intrinsic sizing, flexbox, CSS grid, and table layout emitting deterministic `PaintCmd` and `HitRegion` output (`layout_document_v2`).
- **ZeroRun V2 Engine (`src/compiler/`, `src/vm/`, `src/webapi/`, `src/bin/zerorun.rs`):**
  - 64-bit IEEE-754 NaN-boxed `JsWord` values, hidden-class `ShapeTable`, inline caches (`PropIc`), bounded mark-sweep garbage collector (`reg_gc.rs`), lazy inner-function compilation + `O(1)` compiler string/identifier pools (`reg_lazy.rs`), `ForLoopRange` fused loops, lexical strict-mode `this` (`RegProtoCode.is_strict`), canonical `Object.getPrototypeOf({}) === Object.prototype`, own-slot-first host-method dispatch + 13-method `Reflect` allowlist, host-boundary `appendChild(script) -> onload` commutativity, unified WebIDL prototype chain (`181` constructors), zero-heap startup (`vm.heap_len() == 0`), and single-pass TypeScript type erasure (`strip_typescript`).
- **Verified Test & Parity Scorecard:**
  - `244/244` `blindbrowser` (`71` lib unit + `173` integration across `34` test runners) + `107/107` `cosmic_bridge` = **`351/351` release tests** (`0` warnings), and **`258/258` live Node/V8 ES2022 differential parity**.
- **Multi-Tab CoW Agent DOM (`src/browser/`):**
  - Scoped `localStorage`/`sessionStorage`, capture/bubble DOM event dispatch, multi-tab `BrowserWorkspace`, compact `BrowserTab::agent_snapshot()` trees with SHA-256 `state_sha256` digests, and speculative `BrowserTab::fork_cow()` CoW branching.

## Build & Verify From Source

```bash
env -u RUSTFLAGS cargo test --release --offline
env -u RUSTFLAGS cargo check --all-targets --offline
env -u RUSTFLAGS cargo build --lib --target wasm32-unknown-unknown --release --offline
env -u RUSTFLAGS cargo build --release --offline --bin zerorun
./target/release/zerorun bench
```

## License

Licensed under the [Apache License, Version 2.0](LICENSE).
