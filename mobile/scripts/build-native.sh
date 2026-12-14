#!/bin/sh
# Builds the Rust protocol core as UnsealProto.xcframework (iPhone, simulator and, for the tests, macOS).
# Run it once after cloning and again whenever desktop/crates/unseal-proto changes.
set -e
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
OUT="$ROOT/packages/unseal_native/ios/unseal_native/UnsealKit/Frameworks"
TARGETS="aarch64-apple-ios aarch64-apple-ios-sim aarch64-apple-darwin"
export IPHONEOS_DEPLOYMENT_TARGET=17.0 MACOSX_DEPLOYMENT_TARGET=14.0
rustup target add $TARGETS
cd "$ROOT/rust"
set --
for T in $TARGETS; do
  cargo build --release --locked --lib --target "$T"
  set -- "$@" -library "target/$T/release/libunseal_mobile_ffi.a" -headers include
done
rm -rf "$OUT/UnsealProto.xcframework"; mkdir -p "$OUT"
xcodebuild -create-xcframework "$@" -output "$OUT/UnsealProto.xcframework"
