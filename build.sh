#!/bin/sh
# Tests the crate, then builds the plugin package: ahanin-linked-connectors.zip next to this script.
# Needs Rust (rust-toolchain.toml names the version) and wasm-tools (cargo install wasm-tools --locked).
set -eu
cd "$(dirname "$0")"
ID=ahanin-linked-connectors
for t in cargo wasm-tools zip; do
  command -v "$t" >/dev/null || { echo "$t is missing" >&2; exit 1; }
done
# keep this machine's folders out of the component
RUSTFLAGS="--remap-path-prefix=$PWD=. --remap-path-prefix=${CARGO_HOME:-$HOME/.cargo}=cargo"
export RUSTFLAGS
(cd linked-connectors-src && cargo test --locked && cargo build --locked --release --target wasm32-unknown-unknown)
wasm-tools component new linked-connectors-src/target/wasm32-unknown-unknown/release/linked_connectors_src.wasm -o "$ID/linked-connectors.wasm"
rm -f "$ID.zip"
cp LICENSE "$ID/LICENSE"
(cd "$ID" && zip -qX "../$ID.zip" plugin.json linked-connectors.wasm LICENSE)
rm "$ID/LICENSE"
echo "built: $PWD/$ID.zip"
