#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."

target_dir="${CARGO_TARGET_DIR:-target}"
nice -n 10 cargo build -p kickback --profile wasm-release --target wasm32-unknown-unknown -j 6
rm -rf dist
wasm-bindgen --target web --no-typescript --remove-name-section --out-dir dist --out-name kickback \
  "$target_dir/wasm32-unknown-unknown/wasm-release/kickback.wasm"
if command -v wasm-opt >/dev/null; then
  wasm-opt -Oz --all-features -o dist/kickback_bg.wasm dist/kickback_bg.wasm
fi
cp web/index.html dist/
gzip -9k dist/kickback_bg.wasm dist/kickback.js
