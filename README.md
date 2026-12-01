# BlindBrowser + ZeroRun V2 (`v0.0.5` Alpha)

**Release `0.0.5` (Alpha):** Active pre-`v0.1.0` alpha milestone building toward full `v0.1.0` Top-100 SPA causal hydration and visual parity (adding bounded mark-sweep GC, lazy inner-function compilation, canonical `Object.prototype` / strict-mode `this` semantics, own-slot-first host dispatch, sandboxed inert `HTMLIFrameElement`, and a `9`-module codebase layout). `v0.1.0` remains explicitly reserved for full Top-100 causal hydration + headless Chromium visual parity.

Zero-dependency, `#![forbid(unsafe_code)]`, W^X-enforced secure browser engine, HTML5/CSS3/SVG/Canvas2D layout pipeline, capability-gated non-JIT 64-bit NaN-boxed register JavaScript/TypeScript runtime (`ZeroRun V2`), and native agentic copy-on-write (`CoW`) DOM engine.

Live demo running inside the air-gapped BlindOS desktop: **https://blindlabs.ai/os/**

## Quick Install (Linux `x86_64` / `aarch64`)

Prebuilt statically linked zero-dependency ELF binaries (`0 PT_INTERP`, `0 DT_NEEDED`, `< 2 MiB` compressed) are published on [GitHub Releases](https://github.com/blindlabs-ai/blindbrowser/releases):

```bash
curl -fsSL https://raw.githubusercontent.com/blindlabs-ai/blindbrowser/main/scripts/install.sh | bash
```

This verifies `SHA256SUMS.txt`, runs `blindbrowser --self-check --offline`, and installs `blindbrowser`, `zerorun`, `cosmic_bridge`, and `bb_media_kernels_zcc` into `~/.local/bin`.

### Launch on Your Laptop

```bash
# Desktop X11/XWayland browser (auto-spawns its local TLS 1.3 / H.2 fetch airlock)
blindbrowser https://blindlabs.ai

# Offline self-check (DOM/JS, SSRF airlock, H.264 DoS guard, video ring)
blindbrowser --self-check --offline

# Standalone ZeroRun V2 JS/TS CLI
zerorun eval "const o = {}; Object.defineProperty(o, 'x', { get: () => 42 }); o.x"
zerorun bench
```

## Security & Architecture Invariants

- **Zero External Dependencies & Clean `9`-Module Layout:** `Cargo.lock` contains `0` third-party crates (`"source =" == 0`). `src/` is organized into `9` semantic domains (`constants/`, `compiler/`, `vm/`, `webapi/`, `dom/`, `css/`, `render/`, `browser/`, `legacy_vm/`) with `0` `#[path]` overrides and `0` Type-2 code clones (`-86.8%` duplicate LOC; `ripwire --lint` `findings=0`).
- **Memory & W^X Safety:** `#![forbid(unsafe_code)]` crate-wide; both `ZeroJS` (`legacy_vm/`) and `ZeroRun V2` (`vm/`) compile scripts to pure-data register bytecode with zero JIT executable memory generation, eliminating JIT-spray and type-confusion RCE classes.
- **Fail-Closed Capability Airlocks:**
  - Dynamic code execution (`eval`, `Function`, `new Function`, dynamic `import(...)`, string `setTimeout`/`setInterval`) traps deterministically with `JsTrap::DynamicCodeForbidden`.
  - Prototype pollution (`__proto__`, `Object`/`Array`/`Element`/`Node`/`Comment`/`WebSocket` `.prototype` writes, `Reflect.setPrototypeOf`) traps with `JsTrap::PrototypePollutionBlocked`.
  - Per-script fuel isolation (`200,000` ticks default with zero-overhead cold-path `FuelExhaustTrace`), bounded mark-sweep GC (`HeapLimitExceeded` `105 -> 0` across Top-100), DOM node caps (`8,192`), SSRF airlocks, and egress policy guards (`JsTrap::EgressBlocked`).
- **HTML5 Tree Builder, Comments, Inert Scripts, Forms, SVG & Canvas2D (`src/dom/`, `src/render/`):**
  - Spec-aligned HTML5 entity decoding, `NodeKind::Comment(String)` (`nodeType === 8`) for streaming SSR hydration, inert `<script>` elements with isolated data-block `.textContent` (`application/json`, `application/ld+json`, `importmap`), 7-operator CSS attribute selectors (`[attr]`, `=`, `*=`, `^=`, `$=`, `~=`, `|=`), sandboxed inert `HTMLIFrameElement` via DOM APIs (while static HTML `<iframe>`, `<object>`, `<embed>`, `<applet>`, `<base>`, `<script>`, `on*`, `srcdoc`, and unsafe URL schemes remain stripped on `innerHTML`/HTML sanitization).
  - Pure-integer SVG path/shape parsing, rasterization, and `Canvas2dContext` 2D drawing.
- **CSS Selectors, Cascade, Flexbox, Grid & Tables (`src/css/`):**
  - Combinator & pseudo-class selector matching, specificity cascade, `MediaEnv` media queries, custom properties, Shadow DOM flat-tree layout, intrinsic sizing, flexbox, CSS grid, and table layout emitting deterministic `PaintCmd` and `HitRegion` output (`layout_document_v2`).
- **ZeroRun V2 Engine (`src/compiler/`, `src/vm/`, `src/webapi/`, `src/bin/zerorun.rs`):**
  - 64-bit IEEE-754 NaN-boxed `JsWord` values, hidden-class `ShapeTable`, inline caches (`PropIc`), bounded mark-sweep garbage collector (`reg_gc.rs`), lazy inner-function compilation + `O(1)` compiler string/identifier pools (`reg_lazy.rs`, `18.2x` compile speedup on a `9.86 MiB` YouTube bundle: `4,218 ms -> 231.57 ms`), `ForLoopRange` fused loops, lexical strict-mode `this` (`RegProtoCode.is_strict`), canonical `Object.getPrototypeOf({}) === Object.prototype`, own-slot-first host-method dispatch + 13-method `Reflect` allowlist, host-boundary `appendChild(script) -> onload` commutativity, unified WebIDL prototype chain (`181` constructors), zero-heap startup (`vm.heap_len() == 0`), and single-pass TypeScript type erasure (`strip_typescript`).
- **Verified Quality & Counterfactual Top-100 Hydration Scorecard:**
  - **Tests & Static Verification:** `161/161` release tests (`0` warnings), `258/258` strict live V8 differential parity (`Node v22`), `zero-check 1000/1000/0`, `zero-cc blockers=0`, `ripwire --lint findings=0`.
  - **Two-Column Counterfactual Top-100 Sweep (`JS=OFF` vs `JS=ON`, `91` live HTTP 200 origins, `1598/1598` scripts / `195.21 MiB`):** `SSR_Readable (JS=OFF) = 76/100`, `JS_Causally_Mutated (0 fatal trap) = 30/100`, `raw_delta = 55/100`, `dom_nodes = +916`, `HeapLimitExceeded = 0`.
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
