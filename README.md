# BlindBrowser V2 + ZeroRun V2 (ZeroJS / ZeroTS)

Zero-dependency, `#![forbid(unsafe_code)]`, native + `wasm32-unknown-unknown` secure browser engine, full HTML5/CSS/SVG/Canvas2D layout pipeline, capability-gated non-JIT 64-bit NaN-boxed register JavaScript/TypeScript runtime (`ZeroRun V2`), and native agentic copy-on-write (`CoW`) DOM engine.

## Security & Architecture Invariants

- **Zero External Dependencies:** `Cargo.lock` contains `0` third-party crates (`"source =" == 0`).
- **Memory & W^X Safety:** `#![forbid(unsafe_code)]` crate-wide; both `ZeroJS` (Stage 1) and `ZeroRun V2` (`RegVm`) compile scripts to pure-data bytecode IR with zero JIT executable memory generation, eliminating JIT-spray and type-confusion RCE classes.
- **HTML5 Tree Builder, Forms, SVG & Canvas2D (`src/html5_*.rs`, `src/svg_*.rs`):**
  - Spec-aligned HTML5 entity decoding, implicit tag closure, form validation, and fail-closed sanitization (stripping `<iframe>`, `<object>`, `<embed>`, `<applet>`, `<base>`, inline `on*` handlers, `srcdoc`, and unsafe URL schemes).
  - Pure-integer SVG path/shape parsing, rasterization, and `Canvas2dContext` 2D drawing.
- **CSS Selectors, Cascade, Flexbox, Grid & Tables (`src/css_*.rs`):**
  - Combinator & pseudo-class selector matching, specificity cascade, `MediaEnv` media queries, custom properties, intrinsic sizing, flexbox, CSS grid, and table layout emitting deterministic `PaintCmd` and `HitRegion` output (`layout_document_v2`, plus Stage-1 `compute_layout`).
- **Browser Storage, Events & Multi-Tab Chrome (`src/browser_*.rs`, `src/agent_dom.rs`):**
  - Scoped `localStorage`/`sessionStorage`, capture/bubble DOM event dispatch, multi-tab `BrowserWorkspace`, compact `BrowserTab::agent_snapshot()` trees with SHA-256 `state_sha256` digests, and speculative `BrowserTab::fork_cow()` CoW branching.
- **ZeroRun V2 Engine (`src/nanbox.rs`, `src/ts_strip.rs`, `src/reg_*.rs`, `src/bin/zerorun.rs`):**
  - 64-bit IEEE-754 NaN-boxed `JsWord` values, hidden-class `ShapeTable`, inline caches (`PropIc`), `ForLoopRange` fused loop opcode, closures with shared open upvalues, destructuring, classes, `try`/`catch`, `Promise`/microtask `async`/`await`, and single-pass TypeScript type erasure (`strip_typescript`).
  - Fail-closed traps on `eval`/`Function` (`JsTrap::DynamicCodeForbidden`), prototype pollution (`JsTrap::PrototypePollutionBlocked`), fuel/heap/depth exhaustion, and egress policy violations (`JsTrap::EgressBlocked`).
  - Standalone `zerorun` CLI (`run`, `eval`, `strip`, `bench`).

## Quick Verification

```bash
env -u RUSTFLAGS cargo test --release --offline
env -u RUSTFLAGS cargo clippy --all-targets --offline -- -D warnings
env -u RUSTFLAGS cargo build --lib --target wasm32-unknown-unknown --release --offline
env -u RUSTFLAGS cargo build --release --offline --bin zerorun
./target/release/zerorun bench
```
