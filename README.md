# BlindBrowser + ZeroRun V2 (`v0.0.7` Alpha)

**Release `0.0.7` (Alpha):** Active pre-`v0.1.0` alpha milestone delivering instant `< 25 ms` interactive browser startup with `0` synchronous network fetches before frame 0, an origin-keyed HTTP/1.1 + HTTP/2 + TLS 1.3 connection pool with concurrent subresource prefetching, indexed CSS `RuleIndex` cascade + `Arc` copy-on-write custom properties + `<pre>` inline formatting fixes, `< 0.5 ms` paint-only incremental `TextRun` patching with `DirtyRegion::SubRect` 60 Hz X11 presentation, and zero-allocation DOM/CSSOM inline-cache fast paths. `v0.1.0` remains explicitly reserved for full Top-100 SPA causal hydration and headless Chromium visual parity.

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

## What's New in `v0.0.7`

- **Instant `< 25 ms` Startup & Connection-Pooled Network Airlock:**
  - Interactive cold startup in `< 25 ms` to frame 0 with `0` synchronous network fetches before initial paint (`AsyncJob::LoadPage` + non-blocking socket polling).
  - Origin-keyed persistent HTTP/1.1 keep-alive + HTTP/2 + TLS 1.3 connection pool (`accept_count == 1` across repeated same-origin requests vs `4` cold TLS handshakes) and concurrent subresource prefetching (`4 x 60 ms` parallel overlap) with fail-closed SSRF / path-traversal / token-smuggling filters.
- **Indexed CSS `RuleIndex`, `Arc` CoW Vars & `<pre>` Inline Formatting:**
  - Replaced linear selector scanning with an indexed `RuleIndex` (`#id`, `.class`, tag, universal buckets) with bit-exact cascade parity (`!important`, `:hover`, `:host`, `::slotted`, Shadow DOM) and `Arc` copy-on-write custom property maps (`--var`), speeding full `layout_document_v2` on `6,397`-node pages from `245.11 ms` to `36.03 ms` (`6.8x`) and `load_page` from `273.22 ms` to `72.05 ms` (`3.8x`).
  - Fixed `<pre>` / `white-space: pre` inline layout (`28,092 px -> 402 px` measured box on `6,397`-node live `blindlabs.ai` hero ASCII canvas).
- **`< 0.5 ms` Paint-Only `rAF` Patching & 60 Hz X11 `DirtyRegion::SubRect`:**
  - Incremental `patch_paint_only()` + `patch_text_run()` updates text and inline color/background changes in place (`p50 = 0.124 ms`, `p99 = 0.244 ms` on `6,549` nodes / `258` rules) with fail-closed fallback to full relayout on structural, width, newline, or `!important` changes and bit-exact `PaintCmd` parity.
  - X11 `DirtyRegion::SubRect` damage presentation (`< 30%` wire bytes, `p99 < 8 ms`, bit-exact pixel parity vs full-frame upload); `120`-frame `60 Hz` `requestAnimationFrame` benchmark averages `1.114 ms/frame` (`6.7%` of one core, `0` full relayouts, `8.7%` viewport dirty rect).
- **Zero-Allocation DOM/CSSOM Inline-Cache Fast Paths:**
  - Added fast-path DOM/CSSOM property/method dispatch (`PropIc`) keeping `60`-frame `textContent` / `style` setter loops at `p50 = 2.61 ms`, `p99 = 3.94 ms` with `0` heap growth (`heap_init == heap_60`) and `0` string-intern pool growth, while preserving all `Signal-2` prototype-pollution and W^X guards.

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
  - **Tests & Parity:** `172/172` `blindbrowser` + `82/82` `cosmic_bridge` = `254/254` release tests (`0` warnings), `258/258` strict live V8 parity (`Node v22`) + `12/12` Signal-2 security locks, `zero-check 1000/1000/0`, `zero-cc blockers=0`, `ripwire --lint findings=0`.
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
