#!/bin/bash
# Builds target/Unseal.app (LSUIElement) with ad-hoc signature. No Xcode needed.
set -euo pipefail
cd "$(dirname "$0")/../.."
PROFILE=${PROFILE:-release}
if [ "$PROFILE" = release ]; then cargo build --release -p unseal-agent -p unseal-nm-host; else cargo build -p unseal-agent -p unseal-nm-host; fi
OUT=target/Unseal.app
rm -rf "$OUT"; mkdir -p "$OUT/Contents/MacOS" "$OUT/Contents/Resources"
cp packaging/macos/Info.plist "$OUT/Contents/Info.plist"
cp packaging/icon/Unseal.icns "$OUT/Contents/Resources/"
cp target/$PROFILE/unseal-agent target/$PROFILE/unseal-nm-host "$OUT/Contents/MacOS/"
# Hardened runtime is not optional: without it other programs can inject code. Any failure stops the build.
# CODESIGN_ID: a "Developer ID Application" certificate, needed before giving the app to other people.
ID=${CODESIGN_ID:--}
for f in "$OUT/Contents/MacOS/unseal-nm-host" "$OUT/Contents/MacOS/unseal-agent" "$OUT"; do codesign --force -s "$ID" -o runtime "$f"; done
codesign --verify --strict --deep "$OUT"
for f in unseal-nm-host unseal-agent; do
  FLAGS=$(codesign -dv "$OUT/Contents/MacOS/$f" 2>&1)
  grep -q 'flags=.*runtime' <<<"$FLAGS" || { echo "$f is signed without the hardened runtime" >&2; exit 1; }
done
echo "built $OUT"
