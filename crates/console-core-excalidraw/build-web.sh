#!/bin/sh
# Keep the Mermaid parser out of everyday pointer and editing work.
set -eu
cd "$(dirname "$0")/../.."
profile=${1:-release}
case "$profile" in
  dev) folder=debug ;;
  release) folder=release ;;
  *) echo "Use dev or release" >&2; exit 2 ;;
esac
out="${CARGO_TARGET_DIR:-target}/wasm32-unknown-unknown/$folder"
build_editor() {
  cargo rustc --offline --locked --profile "$profile" --target wasm32-unknown-unknown \
    -p console-core-excalidraw --lib --features "$1" --crate-type cdylib -- -C link-arg=--strip-all
}
build_editor bridge,mermaid
cp "$out/console_core_excalidraw.wasm" "$out/console_core_excalidraw_mermaid.wasm"
build_editor bridge

sh crates/console-core-excalidraw/build-modules.sh "$out"
