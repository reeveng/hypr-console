#!/bin/sh
# The browser loads the worker by URL, so keep it beside the host bundles.
set -eu
editor=$(dirname "$0")
tsc -p "$editor/tsconfig.json"
esbuild "$editor/island.ts" "$editor/editor.ts" "$editor/gesture-worker.ts" \
  --bundle --platform=browser --target=es2022 --format=esm \
  --out-extension:.js=.mjs --outdir="${1:?pass the directory with the drawing Wasm files}"
