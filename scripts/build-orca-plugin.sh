#!/usr/bin/env bash
# Assemble the Orca plugin into target/orca-plugin/, ready for
# `orca plugin install`: integrations/orca, the page and wasm office of
# `pixtuoid web`, and this platform's binary. Needs what build-web-app.sh does.
set -euo pipefail
cd "$(dirname "$0")/.."
scripts/build-web-app.sh
cargo build --profile release-local -p pixtuoid --features web
out=target/orca-plugin
web=crates/pixtuoid/src/web
rm -rf "$out"
mkdir -p "$out/bin" "$out/src"
cp integrations/orca/{orca-plugin.json,README.md,icon.png} LICENSE "$out/"
cp integrations/orca/src/{office,protocol,worker}.ts "$out/src/"
cp -r integrations/orca/panel "$out/"
cp "$web/app.js" "$web/app.css" "$web"/dist/pixtuoid_web{.js,_bg.wasm} "$out/panel/"
# The browser's page, with the panel's styles over it.
sed 's|<link rel="stylesheet" href="./app.css" />|&\n    <link rel="stylesheet" href="./panel.css" />|' \
    "$web/index.html" > "$out/panel/index.html"
bin=pixtuoid
if [[ -f target/release-local/pixtuoid.exe ]]; then bin=pixtuoid.exe; fi
cp "target/release-local/$bin" "$out/bin/"
