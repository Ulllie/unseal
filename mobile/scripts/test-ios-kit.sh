#!/bin/sh
# Tests the iPhone logic (UnsealKit) on the Mac. Needs build-native-ios.sh to have run once; works with the Command
# Line Tools alone, which hide the Testing framework outside the default search paths.
set -e
cd "$(dirname "$0")/../packages/unseal_native/ios/unseal_native/UnsealKit"
DEV="$(xcode-select -p)/Library/Developer"
if [ -d "$DEV/Frameworks/Testing.framework" ]; then
  set -- -Xswiftc "-F$DEV/Frameworks" -Xlinker "-F$DEV/Frameworks" -Xlinker -rpath -Xlinker "$DEV/Frameworks" -Xlinker -rpath -Xlinker "$DEV/usr/lib" "$@"
fi
swift test "$@"
