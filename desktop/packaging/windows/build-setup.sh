#!/bin/bash
# Builds target/Unseal-Setup.exe on a Mac or Linux. Needs mingw-w64 and NSIS (`brew install mingw-w64 makensis`) and
# `rustup target add x86_64-pc-windows-gnu`. Nothing is signed.
set -euo pipefail
cd "$(dirname "$0")/../.."
TARGET=x86_64-pc-windows-gnu
VERSION=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
# the home folder of whoever builds has no place in the programs
export RUSTFLAGS="--remap-path-prefix=$HOME=~"
cargo build --release --target $TARGET -p unseal-agent -p unseal-nm-host
DIR=$PWD/target/$TARGET/release
# A DLL of the compiler would be missing on the user's PC.
for f in unseal-agent unseal-nm-host; do
  if x86_64-w64-mingw32-objdump -p "$DIR/$f.exe" | grep -iE 'DLL Name: (lib|zlib)'; then echo "$f needs a DLL that Windows does not have" >&2; exit 1; fi
done
SIZE_KB=$(( $(cat "$DIR/unseal-agent.exe" "$DIR/unseal-nm-host.exe" | wc -c) / 1024 ))
# makensis crashes without a UTF-8 locale
LC_ALL=en_US.UTF-8 makensis -V2 -WX -DVERSION="$VERSION" -DSIZE_KB="$SIZE_KB" -DDIR="$DIR" -DICON="$PWD/packaging/icon/Unseal.ico" -DOUT="$PWD/target/Unseal-Setup.exe" packaging/windows/unseal.nsi
echo "built target/Unseal-Setup.exe"
