#!/usr/bin/env bash
# Build, sign and install the TV app: pack.sh <pc address> <tv address>
# Needs Tizen Studio's CLI ($TIZEN_STUDIO), a Samsung certificate profile
# ($TIZEN_PROFILE) for this TV, and the TV in developer mode for this PC.
set -euo pipefail
pc="http://$1"
studio="${TIZEN_STUDIO:-$LOCALAPPDATA/Programs/tizen-studio}"
tizen="$studio/tools/ide/bin/tizen" sdb="$studio/tools/sdb"
[ -f "$tizen.bat" ] && tizen="$tizen.bat"
here="$(cd "$(dirname "$0")" && pwd)"
out="$here/../../../target/tv-app"
rm -rf "$out" && mkdir -p "$out/src"
cp "$here/config.xml" "$here/icon.png" "$out/src/"
sed "s|@PC@|$pc|" "$here/index.html" > "$out/src/index.html"
"$tizen" package -t wgt -s "${TIZEN_PROFILE:-pixtuoid}" -o "$out" -- "$out/src"
# The TV refuses a file name with a space, and a certificate it was not given.
for made in "$out"/*.wgt; do mv "$made" "$out/office.wgt"; done
# The TV takes apps only from this PC's own address: go through relay.ts.
bun "$here/relay.ts" "$1" "$2" & relay=$!
trap 'kill $relay 2>/dev/null || true' EXIT
sleep 2
"$sdb" connect 127.0.0.1 || true
sleep 2
# sdb names a local port either by address or as an emulator.
tv="$("$sdb" devices | tr -d '\r' | awk '/26101/ && $2 == "device" { print $1; exit }')"
[ -n "$tv" ] || { echo "the TV did not accept this PC: check its developer mode address, then hold its power button to restart it" >&2; exit 1; }
"$tizen" install-permit -s "$tv"
"$tizen" install -n office.wgt -s "$tv" -- "$out"
"$tizen" run -p Pixtuoid01.Office -s "$tv" || echo "installed; open it from the TV's Apps"
