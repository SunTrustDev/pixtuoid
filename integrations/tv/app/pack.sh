#!/usr/bin/env bash
# Build, sign and install the TV app: pack.sh <pc address> <tv address>
# Needs Tizen Studio's CLI ($TIZEN_STUDIO), a Samsung certificate profile
# ($TIZEN_PROFILE) for this TV, and the TV in developer mode for this PC.
set -euo pipefail
pc="http://$1" tv="$2:26101"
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
"$sdb" connect "$tv"
"$tizen" install-permit -s "$tv"
"$tizen" install -n office.wgt -s "$tv" -- "$out"
"$tizen" run -p Pixtuoid01.Office -s "$tv" || echo "installed; open it from the TV's Apps"
