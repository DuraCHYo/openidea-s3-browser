#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")"

CARGO="${CARGO:-$(command -v cargo || echo "$HOME/.cargo/bin/cargo")}"
"$CARGO" test
"$CARGO" build --release --target wasm32-wasip2
mkdir -p dist
cp target/wasm32-wasip2/release/depishev_openidea_s3_browser.wasm dist/plugin.wasm
echo "built dist/plugin.wasm"
