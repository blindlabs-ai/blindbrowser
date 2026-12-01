# BlindBrowser + ZeroRun V2 (`v0.0.6` Alpha)

**Release `0.0.6` (Alpha):** Active pre-`v0.1.0` alpha milestone delivering buttery desktop Linux X11/EWMH performance, Freedesktop desktop integration, a clean single-engine `8`-domain + `34`-module WebAPI architecture (legacy VM retired), capability-exact realm security fixes, and an external Chrome 144 canary harness. `v0.1.0` remains explicitly reserved for full Top-100 SPA causal hydration and headless Chromium visual parity.

Zero-dependency, `#![forbid(unsafe_code)]`, W^X-enforced secure browser engine, HTML5/CSS3/SVG/Canvas2D layout pipeline, capability-gated non-JIT 64-bit NaN-boxed register JavaScript/TypeScript runtime (`ZeroRun V2`), and native agentic copy-on-write (`CoW`) DOM engine.

Live demo running inside the air-gapped BlindOS desktop: **https://blindlabs.ai/os/**

## Quick Install (Linux `x86_64` / `aarch64`)

Prebuilt statically linked zero-dependency ELF binaries (`0 PT_INTERP`, `0 DT_NEEDED`, `< 2 MiB` compressed) are published on [GitHub Releases](https://github.com/blindlabs-ai/blindbrowser/releases):

```bash
curl -fsSL https://raw.githubusercontent.com/blindlabs-ai/blindbrowser/main/scripts/install.sh | bash
```

This verifies `SHA256SUMS.txt`, runs `blindbrowser --self-check --offline`, installs `blindbrowser`, `zerorun`, `cosmic_bridge`, and `bb_media_kernels_zcc` into `~/.local/bin`, and registers the Freedesktop desktop entry (`blindbrowser.desktop`, `StartupWMClass=BlindBrowser`) and SVG app icon (`blindbrowser.svg`) under `${XDG_DATA_HOME:-~/.local/share}` (running `update-desktop-database`). Supports `--no-desktop` (headless/CI), `--prefix <dir>`, `--version <ver>`, and `--uninstall` (via `bash -s -- <flags>`).

### Launch on Your Laptop

```bash
# Desktop X11/XWayland browser (native OS titlebar; pass --borderless for frameless mode)
blindbrowser https://blindlabs.ai

# Offline self-check (DOM/JS, SSRF airlock, H.264 DoS guard, video ring)
blindbrowser --self-check --offline

# Standalone ZeroRun V2 JS/TS CLI
zerorun eval "const o = {}; Object.defineProperty(o, 'x', { get: () => 42 }); o.x"
zerorun bench
```

## What's New in `v0.0.6`

- **Desktop Linux UX & X11/EWMH Performance:**
  - Zero-network `resize()` (`p99 < 5 ms`), cached tab switching, and non-blocking async page navigation (`AsyncJob::LoadPage`).
  - Core X11 `CopyArea` (opcode `62`) scroll-blitting with bit-exact pixel parity (`60`-frame `p99 < 8 ms`, `< 25%` wire bytes), omnibox dirty-rect upload (`p99 < 2 ms`, `< 15%` wire bytes), glyph bitmap cache, `>= 5x` faster 3-band rounded-rect rasterizer, and X11 event coalescing (`<= 256`/frame).
  - Native OS minimize/maximize/close window decorations by default (`--borderless` opt-in with `[ - ] [ [] ] [ X ]`), `WM_DELETE_WINDOW`, and `_NET_WM_NAME` / `_NET_WM_PID` / `_NET_WM_ICON`.
- **Single-Engine Clean Architecture:** Retired `src/legacy_vm/` (`12 -> 0` files, replaced by `191`-LOC `src/js_policy.rs`) and decomposed `src/webapi/` into `34` focused modules (`max_webapi_loc = 588 <= 600`, `0` `#[path]` overrides, `0` Type-2 code clones).
- **Capability-Exact Realm Security & External Chrome 144 Canary:**
  - All `12/12` Signal-2 security locks remain fail-closed (`PrototypePollutionBlocked`, `DynamicCodeForbidden`, SSRF/egress caps) with `RegVm::new(JsPolicy::default()).heap_len() == 0`.
  - Eliminated three `"constructor"` false positives, advancing live YouTube `yt_kevlar.js` past `PrototypePollutionBlocked` (`heap = 27,213`).
  - Added pure-stdlib external Chromium canary (`tools/chromium_pstar_oracle.py`, `median_text_recall = 0.9828` across `10` sites).

## Security & Architecture Invariants

- **Zero External Dependencies & Clean Module Layout:** `Cargo.lock` contains `0` third-party crates (`"source =" == 0`). `src/` is organized into `8` semantic domains (`constants/`, `compiler/`, `vm/`, `webapi/` across `34` modules, `dom/`, `css/`, `render/`, `browser/`) plus `js_policy.rs`, with `0` `#[path]` overrides and `0` Type-2 code clones (`ripwire --lint` `findings=0`).
- **Memory & W^X Safety:** `#![forbid(unsafe_code)]` crate-wide; `ZeroRun V2` (`vm/`) compiles scripts to pure-data register bytecode with zero JIT executable memory generation, eliminating JIT-spray and type-confusion RCE classes.
- **Fail-Closed Capability Airlocks:**
  - Dynamic code execution (`eval`, `Function`, `new Function`, dynamic `import(...)`, string `setTimeout`/`setInterval`) traps deterministically with `JsTrap::DynamicCodeForbidden`.
  - Prototype pollution (`__proto__`, `Object`/`Array`/`Element`/`Node`/`Comment`/`WebSocket` `.prototype` writes, `Reflect.setPrototypeOf`) traps with `JsTrap::PrototypePollutionBlocked`.
  - Per-script fuel isolation (`200,000` ticks default with zero-overhead cold-path `FuelExhaustTrace`), bounded mark-sweep GC (`HeapLimitExceeded = 0` across Top-100), DOM node caps (`8,192`), SSRF airlocks, and egress policy guards (`JsTrap::EgressBlocked`).
- **HTML5 Tree Builder, Comments, Inert Scripts, Forms, SVG & Canvas2D (`src/dom/`, `src/render/`):**
  - Spec-aligned HTML5 entity decoding, `NodeKind::Comment(String)` (`nodeType === 8`) for streaming SSR hydration, inert `<script>` elements with isolated data-block `.textContent` (`application/json`, `application/ld+json`, `importmap`), 7-operator CSS attribute selectors (`[attr]`, `=`, `*=`, `^=`, `$=`, `~=`, `|=`), sandboxed inert `HTMLIFrameElement` via DOM APIs (while static HTML `<iframe>`, `<object>`, `<embed>`, `<applet>`, `<base>`, `<script>`, `on*`, `srcdoc`, and unsafe URL schemes remain stripped on `innerHTML`/HTML sanitization), plus pure-integer SVG and `Canvas2dContext` 2D drawing.
- **CSS Selectors, Cascade, Flexbox, Grid & Tables (`src/css/`):**
  - Combinator & pseudo-class selector matching, specificity cascade, `MediaEnv` media queries, custom properties, Shadow DOM flat-tree layout, intrinsic sizing, flexbox, CSS grid, and table layout emitting deterministic `PaintCmd` and `HitRegion` output (`layout_document_v2`).
- **ZeroRun V2 Engine (`src/compiler/`, `src/vm/`, `src/webapi/`, `src/bin/zerorun.rs`):**
  - 64-bit IEEE-754 NaN-boxed `JsWord` values, hidden-class `ShapeTable`, inline caches (`PropIc`), bounded mark-sweep garbage collector (`reg_gc.rs`), lazy inner-function compilation + `O(1)` compiler string/identifier pools (`reg_lazy.rs`), `ForLoopRange` fused loops, lexical strict-mode `this` (`RegProtoCode.is_strict`), canonical `Object.getPrototypeOf({}) === Object.prototype`, own-slot-first host-method dispatch + 13-method `Reflect` allowlist, host-boundary `appendChild(script) -> onload` commutativity, unified WebIDL prototype chain (`181` constructors), zero-heap startup (`vm.heap_len() == 0`), and single-pass TypeScript type erasure (`strip_typescript`).
- **Verified Quality & Counterfactual Top-100 Hydration Scorecard:**
  - **Tests & Parity:** `164/164` `blindbrowser` + `74/74` `cosmic_bridge` = `238/238` release tests (`0` warnings), `258/258` strict live V8 parity (`Node v22`) + `12/12` Signal-2 security locks, `zero-check 1000/1000/0`, `zero-cc blockers=0`, `ripwire --lint findings=0`.
  - **Two-Column Counterfactual Top-100 Sweep (`JS=OFF` vs `JS=ON`):** `SSR_Readable = 76/100`, `JS_Causally_Mutated = 30/100`, `dom_nodes = +917`, `HeapLimitExceeded = 0`; external Chromium canary `median_text_recall = 0.9828` across `10` sites.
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
