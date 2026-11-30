# BlindBrowser + ZeroRun V2 (`v0.0.4` Alpha)

**Release `0.0.4` (Alpha):** Active pre-`v0.1.0` alpha milestone building toward native `v0.1.0` Top-100 web SPA support (with `MessageChannel`/`MessagePort`, `Element.animate`/`Animation`, ES2020+ `RegVm`, Shadow DOM, and Custom Elements v1).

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

- **Zero External Dependencies:** `Cargo.lock` contains `0` third-party crates (`"source =" == 0`).
- **Memory & W^X Safety:** `#![forbid(unsafe_code)]` crate-wide; both `ZeroJS` (Stage 1) and `ZeroRun V2` (`RegVm`) compile scripts to pure-data bytecode IR with zero JIT executable memory generation, eliminating JIT-spray and type-confusion RCE classes.
- **Fail-Closed Capability Airlocks (`Signal-2`):**
  - Dynamic code execution (`eval`, `Function`, `new Function`, dynamic `import(...)`, string `setTimeout`/`setInterval`) traps deterministically with `JsTrap::DynamicCodeForbidden`.
  - Prototype pollution (`__proto__`, `Object`/`Array`/`Element`/`Node`/`Comment`/`WebSocket` `.prototype` writes, `Reflect.setPrototypeOf`) traps with `JsTrap::PrototypePollutionBlocked`.
  - Per-script fuel isolation (`200,000` ticks default with zero-overhead cold-path `FuelExhaustTrace`), DOM node caps (`8,192`), SSRF airlocks, and egress policy guards (`JsTrap::EgressBlocked`).
- **HTML5 Tree Builder, Comments, Inert Scripts, Forms, SVG & Canvas2D (`src/html5_*.rs`, `src/svg_*.rs`):**
  - Spec-aligned HTML5 entity decoding, `NodeKind::Comment(String)` (`nodeType === 8`) for React streaming SSR hydration, inert `<script>` elements with isolated data-block `.textContent` (`application/json`, `application/ld+json`, `importmap`), 7-operator CSS attribute selectors (`[attr]`, `=`, `*=`, `^=`, `$=`, `~=`, `|=`), and fail-closed `innerHTML` sanitization (`<iframe>`, `<object>`, `<embed>`, `<applet>`, `<base>`, `<script>`, `on*`, `srcdoc`, unsafe URL schemes).
  - Pure-integer SVG path/shape parsing, rasterization, and `Canvas2dContext` 2D drawing.
- **CSS Selectors, Cascade, Flexbox, Grid & Tables (`src/css_*.rs`):**
  - Combinator & pseudo-class selector matching, specificity cascade, `MediaEnv` media queries, custom properties, intrinsic sizing, flexbox, CSS grid, and table layout emitting deterministic `PaintCmd` and `HitRegion` output (`layout_document_v2`).
- **ZeroRun V2 Engine (`src/nanbox.rs`, `src/ts_strip.rs`, `src/reg_*.rs`, `src/bin/zerorun.rs`):**
  - 64-bit IEEE-754 NaN-boxed `JsWord` values, hidden-class `ShapeTable`, inline caches (`PropIc`), `ForLoopRange` fused loops, ES6 arrow lexical `this`, hoisted `ClassDecl` / `FuncDecl`, generalized `class extends`, `{ get, set }` accessor descriptors, `Proxy`/`Reflect`, `Promise`/microtask `async`/`await`, unified WebIDL prototype chain (`EventTarget -> Node -> Element / CharacterData -> Comment`, `Document`, `WebSocket`), zero-heap startup (`vm.heap_len() == 0`), and single-pass TypeScript type erasure (`strip_typescript`).
- **Global Web Compatibility (Top-100 Live Telemetry):**
  - `984` permille (`1087/1104`, `98.46%`) live sequential non-security pass rate across `89/100` reachable Top-100 websites (`0` `K1-Compile`, `0` `K1-Parse`, `0` `K2-Dom` non-security traps, `145` live fail-closed security traps, `0` remaining verified VM/DOM/parser bugs).
- **Multi-Tab CoW Agent DOM (`src/browser_*.rs`, `src/agent_dom.rs`):**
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
