# Whisky runner plugin

Orivo's official Whisky / D3DMetal runner shipped as a WebAssembly component
(`com.orivo.whisky`). It lists one granted folder, recognises Windows `.exe`
game executables while skipping installers, uninstallers, redistributables and
crash handlers, and prepares a typed launch intent. It never reads a file, so
saves, configs and tokens living in the same folder remain unreachable by
construction.

On the host side, Orivo launches `com.orivo.whisky` profiles with D3DMetal
isolation: validating Whisky's user-installed `wine64` binary, keeping an
Orivo-owned private Wine prefix (never mutating Whisky's `BottleVM.plist` or
container bottles), advertising AVX for Rosetta 2, and refusing DXVK overrides
and Mac App Store builds.

```text
src/lib.rs                the component
build.sh                  builds it; prints the sha256 and byte size to paste
package/manifest.json     the package Orivo ships
package/component.wasm    the committed artefact; `cargo test` checks its digest
```

Tests: `src-tauri/src/whisky_plugin.rs` (real host path — install, profile,
grant, import, D3DMetal launch) and
`plugins/orivo-plugin-sdk/tests/whisky_plugin.rs` (SDK validator and simulator).

Orivo never ships Whisky, Wine, Apple's Game Porting Toolkit, or games.
