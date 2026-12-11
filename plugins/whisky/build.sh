#!/bin/sh
# Rebuild the committed Whisky runner component and print the two values
# `package/manifest.json` has to agree with.
#
# Same reproducibility guarantees as `plugins/ryujinx/build.sh`:
#   * pinned rustc (`rust-toolchain.toml`) with `rust-src` and `wasm32-unknown-unknown`
#   * pinned `wasm-tools` (1.246.2) matching the host's wasmtime
#   * `--remap-path-prefix` stripping every host-specific absolute path
#
# Requires:
#   cargo install wasm-tools --locked --version 1.246.2
#   rustup toolchain install 1.98.1 --component rust-src --target wasm32-unknown-unknown
set -eu

HERE=$(cd "$(dirname "$0")" && pwd)
OUT="$HERE/package/component.wasm"
MODULE="$HERE/target/wasm32-unknown-unknown/release/orivo_whisky_runner.wasm"
WASM_TOOLS_VERSION=1.246.2

command -v wasm-tools >/dev/null 2>&1 || {
  echo "build.sh: wasm-tools is not on PATH (cargo install wasm-tools --locked --version $WASM_TOOLS_VERSION)" >&2
  exit 2
}
have_wasm_tools=$(wasm-tools --version | awk '{print $2}')
[ "$have_wasm_tools" = "$WASM_TOOLS_VERSION" ] || {
  echo "build.sh: wasm-tools $have_wasm_tools is not the pinned $WASM_TOOLS_VERSION; the component" >&2
  echo "          encoding has to match the host's wasmtime, and the digest would differ." >&2
  echo "          cargo install wasm-tools --locked --version $WASM_TOOLS_VERSION" >&2
  exit 2
}

cd "$HERE"
PINNED_RUSTC=$(awk -F'"' '/^channel/ {print $2}' rust-toolchain.toml)
have_rustc=$(rustc --version | awk '{print $2}')
[ "$have_rustc" = "$PINNED_RUSTC" ] || {
  echo "build.sh: rustc $have_rustc is not the pinned $PINNED_RUSTC, so the digest this prints" >&2
  echo "          would not be the one package/manifest.json declares." >&2
  echo "          rustup toolchain install $PINNED_RUSTC --target wasm32-unknown-unknown" >&2
  exit 2
}
rustup target list --installed | grep -qx wasm32-unknown-unknown || {
  echo "build.sh: rustup target add wasm32-unknown-unknown" >&2
  exit 2
}
[ -f "$(rustc --print sysroot)/lib/rustlib/src/rust/library/alloc/src/str.rs" ] || {
  echo "build.sh: the rust-src component is missing, and the digest depends on it" >&2
  echo "          (rustup component add rust-src)." >&2
  exit 2
}

SYSROOT=$(rustc --print sysroot)
CARGO_REGISTRY=${CARGO_HOME:-$HOME/.cargo}
RUSTFLAGS="--remap-path-prefix=$SYSROOT/lib/rustlib/src/rust=/rust\
 --remap-path-prefix=$CARGO_REGISTRY/registry=/cargo/registry\
 --remap-path-prefix=$HERE=/orivo/plugins/whisky"
export RUSTFLAGS

mkdir -p "$(dirname "$OUT")"
cargo build --release --target wasm32-unknown-unknown --locked
wasm-tools component new "$MODULE" -o "$OUT"
wasm-tools strip -d 'producers' -d 'component-type.*' "$OUT" -o "$OUT.stripped"
mv "$OUT.stripped" "$OUT"
wasm-tools validate --features component-model "$OUT"

if LC_ALL=C grep -q "$HOME" "$OUT"; then
  echo "build.sh: the component still embeds an absolute path from this machine." >&2
  exit 1
fi

printf '%s  %s  %s bytes\n' \
  "$(shasum -a 256 "$OUT" | cut -d' ' -f1)" \
  "component.wasm" \
  "$(wc -c <"$OUT" | tr -d ' ')"
echo
echo 'Paste both into package/manifest.json (artifacts[0].sha256 / byteSize) and'
echo 'nothing else: src-tauri/src/whisky_plugin.rs reads them out of that file, so'
echo 'a stale digest fails its own test before anything else does.'
