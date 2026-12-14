#!/bin/sh
# Generates the Swift and Kotlin bindings of unseal-proto (UniFFI library mode). The result is in git.
# Run it when the API of protocol/ changes, then run build-native-ios.sh and build-native-android.sh.
set -e
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT/rust"
cargo build --release --locked
OUT="$ROOT/rust/target/swift-bindings"; rm -rf "$OUT"; mkdir -p "$OUT"
cargo run --release --locked -q --bin uniffi-bindgen -- generate --library target/release/libunseal_mobile_ffi.dylib --language swift --out-dir "$OUT"
# Only the unseal_proto module is needed: the wrapper crate adds no types of its own.
cp "$OUT/unseal_proto.swift" "$ROOT/packages/unseal_native/ios/unseal_native/UnsealKit/Sources/UnsealProtoFFI/unseal_proto.swift"
cp "$OUT/unseal_protoFFI.h" "$ROOT/rust/include/unseal_protoFFI.h"

OUT="$ROOT/rust/target/kotlin-bindings"; rm -rf "$OUT"; mkdir -p "$OUT"
cargo run --release --locked -q --bin uniffi-bindgen -- generate --library target/release/libunseal_mobile_ffi.dylib --language kotlin --no-format --out-dir "$OUT"
KOTLIN="$ROOT/packages/unseal_native/android/src/main/kotlin/uniffi/unseal_proto"; mkdir -p "$KOTLIN"
cp "$OUT/uniffi/unseal_proto/unseal_proto.kt" "$KOTLIN/"
echo "bindings OK"
