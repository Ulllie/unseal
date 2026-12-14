#!/bin/sh
# Regenerates all sides of the border between Dart, Swift and Kotlin from packages/unseal_native/pigeons/messages.dart.
set -e
cd "$(dirname "$0")/../packages/unseal_native"
dart run pigeon --input pigeons/messages.dart
dart format lib/src/messages.g.dart >/dev/null
