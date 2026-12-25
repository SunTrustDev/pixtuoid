#!/usr/bin/env bash
# Build the wasm office `pixtuoid web` embeds, into crates/pixtuoid/src/web/dist/
# (gitignored), for `cargo build -p pixtuoid --features web`.
# wasm-bindgen's CLI must be Cargo.lock's version: $WASM_BINDGEN names it.
# Built for speed, not size as the site's is: it comes off this machine's disk
# and then draws all day.
set -euo pipefail
cd "$(dirname "$0")/.."
RUSTFLAGS="-C target-feature=+simd128" cargo build -p pixtuoid-web --features live \
    --target wasm32-unknown-unknown --release
"${WASM_BINDGEN:-wasm-bindgen}" --target web --no-typescript \
    --out-dir crates/pixtuoid/src/web/dist \
    target/wasm32-unknown-unknown/release/pixtuoid_web.wasm
