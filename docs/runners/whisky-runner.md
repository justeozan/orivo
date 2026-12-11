# Whisky runner plugin (`com.orivo.whisky`)

Orivo ships Whisky / D3DMetal support as a real `orivo-plugin@1` WebAssembly
runner component in [`plugins/whisky/`](../../plugins/whisky/).

## Boundary

- **Guest (`plugins/whisky/src/lib.rs`)**: lists the granted `games` folder
  through `host-files.list-directory` only (`bytes_read == 0`), selects `.exe`
  game files while skipping hidden/AppleDouble entries, installers,
  uninstallers, redistributables and crash handlers, and returns a typed
  `LaunchIntent` with opaque ids only (`x:<lowercase-hex>`).
- **Host (`src-tauri/src/runner_host.rs` + `src-tauri/src/wine_runner.rs`)**:
  resolves a user-selected `Whisky.app` bundle (allowlisted `com.franke.Whisky`
  or `com.isaacmarovitz.Whisky`) or direct `wine64` binary via
  `probe_whisky_wine` (allowing Wine 10+/11 relative `bin/wine64` symlinks
  staying inside `Wine/`, while rejecting escaping symlinks, non-executables,
  non-Mach-O binaries on macOS, and the Mac App Store edition), creates and
  initialises an Orivo-owned private Wine prefix under
  `<app_data>/wine-prefixes/<profile_id>` without touching Whisky's
  `BottleVM.plist` or container bottles, strips inherited
  `WINE*`/`DYLD*`/`WINEDLLOVERRIDES` variables, and sets
  `ROSETTA_ADVERTISE_AVX=1`.

Orivo never bundles, downloads, or redistributes Whisky, Wine, or Apple's Game
Porting Toolkit.

## Building & publishing

1. Rebuild the component reproducibly:
   ```sh
   plugins/whisky/build.sh
   ```
2. Update `sha256` and `byteSize` in `plugins/whisky/package/manifest.json` if
   the component changed, then verify with `pnpm check`.
3. To publish `com.orivo.whisky` in Settings › Plugins › Available, package
   `manifest.json` + `component.wasm` + an Ed25519 `signature.ed25519` into
   `com.orivo.whisky-<version>.orivo-plugin`, publish a signed GitHub release,
   and sign the updated index (`docs/plugins/plugin-registry.md`).
