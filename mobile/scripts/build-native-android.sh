#!/bin/sh
# Builds the Rust protocol core for Android phones (arm64 only: every phone with Android 16 QPR2 is).
# Run it once after cloning and again whenever desktop/crates/unseal-proto changes.
# 35 is the newest platform that this NDK knows; the app itself needs a newer Android.
# Needs the Android NDK and `cargo install cargo-ndk`.
set -e
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
export ANDROID_HOME="${ANDROID_HOME:-$HOME/Library/Android/sdk}"
rustup target add aarch64-linux-android
cd "$ROOT/rust"
cargo ndk --target arm64-v8a --platform 35 --output-dir "$ROOT/packages/unseal_native/android/src/main/jniLibs" build --release --locked --lib
