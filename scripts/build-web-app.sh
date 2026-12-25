#!/usr/bin/env bash
# Build the wasm office `pixtuoid web` embeds, into crates/pixtuoid/src/web/dist/
# (gitignored), for `cargo build -p pixtuoid --features web`.
# wasm-bindgen's CLI must be Cargo.lock's version: $WASM_BINDGEN names it.
set -euo pipefail
cd "$(dirname "$0")/.."
cargo build -p pixtuoid-web --features live --target wasm32-unknown-unknown --profile wasm-release
"${WASM_BINDGEN:-wasm-bindgen}" --target web --no-typescript \
    --out-dir crates/pixtuoid/src/web/dist \
    target/wasm32-unknown-unknown/wasm-release/pixtuoid_web.wasm
