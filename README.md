# Unseal

Unlock the Bitwarden browser extension on a Mac with Touch ID, or on a Mac or a Windows PC with the Face ID or
fingerprint of your phone. Windows Hello is in development.

To the extension Unseal looks like Bitwarden Desktop. There is no cloud and no server: the computer and the phone
talk directly over the local network. The phone never receives your Bitwarden key, and with a phone as the way to unlock
the computer cannot open the saved key without it.

```
 browser extension
        │ native messaging
 unseal-nm-host            relay started by the browser, sees only encrypted messages
        │ Unix socket, named pipe on Windows
 unseal-agent              app in the menu bar or system tray: decides, asks, decrypts
        │ TCP on the local network, Noise
 phone app                 Face ID or fingerprint → returns one share of the key
```

## Where things are

| Folder | What | Language |
|---|---|---|
| [`protocol/`](protocol) | The protocol between computer and phone, without input and output. Used by all three apps | Rust |
| [`desktop/`](desktop) | The app for macOS and Windows, one window for both | Rust, Slint, a little Swift |
| [`mobile/`](mobile) | The iPhone and Android app: shared screens, native logic | Flutter, Swift, Kotlin |
| [`branding/`](branding) | Draws the icons of all apps | Swift |
| [`docs/architecture.md`](docs/architecture.md) | How an unlock works, the words used in the code, names that must not change | |

**Start with [docs/architecture.md](docs/architecture.md).** Then, depending on what you came for:

- the desktop app: `desktop/apps/unseal-agent/src/main.rs` wires everything together;
- what decides about a request on the computer: `desktop/crates/unseal-core/src/coordinator.rs`;
- its window: `desktop/apps/unseal-agent/ui/setup.slint`, the texts in `src/ui/screen.rs` and `src/ui/choice.rs`;
- the screens of the phone: `mobile/lib/home/home_screen.dart`;
- what decides on the phone: `AppController`, once in Swift and once in Kotlin;
- the border between screens and native code: `mobile/packages/unseal_native/pigeons/messages.dart`.

## Build and test

### Mac app

Needs Rust and the Xcode Command Line Tools. macOS 13 or later. In `desktop/`:

```bash
cargo test --workspace            # includes protocol/; uses the Secure Enclave of this Mac
scripts/e2e-full.sh               # the real agent with a simulated phone and a simulated extension
scripts/e2e-extension.sh          # only the way from the extension to the agent
packaging/macos/build-app.sh      # target/Unseal.app
```

Put `Unseal.app` into `/Applications`. The browsers find it through a manifest. Unseal offers to install it during the
set-up. The command for the same shows what it would do until you add `--write`:

```bash
/Applications/Unseal.app/Contents/MacOS/unseal-agent manifests install
```

The test `a_prepared_item_is_not_reused` touches an item of another program in your Keychain on purpose, so macOS may ask
for permission and wait. Without it: `cargo test --workspace -- --skip a_prepared_item_is_not_reused`.

`cargo run -p unseal-agent --features insecure-dev -- --insecure-file-store --insecure-fake-touch-id --ui-shots DIR`
writes every screen as a picture; set `UNSEAL_DATA_DIR` to an empty folder first.

### Windows app

Built on a Mac or Linux. Needs `brew install mingw-w64 makensis` and `rustup target add x86_64-pc-windows-gnu`. In `desktop/`:

```bash
packaging/windows/build-setup.sh  # target/Unseal-Setup.exe, not signed
```

The installer puts the program into `C:\Program Files\Unseal`, lets the phone through Windows Firewall and adds Unseal to
the Start menu and to the list of installed apps. Run a newer one to update. Keys and settings of a user are in
`%LOCALAPPDATA%\Unseal`, with the log `unseal.log`.

### Phone app

Needs Flutter and Rust. The Rust part is built first, once after cloning and again after changes in `protocol/`.
In `mobile/`:

```bash
flutter pub get
flutter test                      # the shared screens
```

**iPhone** (iOS 17 or later, needs Xcode):

```bash
scripts/build-native-ios.sh
scripts/test-ios-kit.sh           # the Swift logic, on the Mac; enough: Command Line Tools
flutter build ios --release       # needs ios/Flutter/Local.xcconfig with DEVELOPMENT_TEAM = …
```

**Android** (16 QPR2 or later, needs the Android SDK, the NDK and `cargo install cargo-ndk`):

```bash
scripts/build-native-android.sh
(cd rust && cargo build --release --locked)                        # the same Rust core for the tests below
(cd android && ./gradlew :unseal_native:testDebugUnitTest)         # the Kotlin logic
flutter build apk --release       # needs android/key.properties, see key.properties.example
```

`gradlew` appears after the first `flutter build apk`.

### Generated files

They are in git, so nobody has to generate them to build. Never edit them by hand.

| Files | From | With |
|---|---|---|
| `unseal_proto.swift`, `unseal_proto.kt`, `unseal_protoFFI.h` | the API of `protocol/` | `mobile/scripts/gen-bindings.sh` |
| `messages.g.dart`, `Messages.g.swift`, `Messages.g.kt` | `pigeons/messages.dart` | `mobile/scripts/gen-channels.sh` |
| `protocol/testvectors.json` | `protocol/tests/vectors.rs` | `UPDATE_VECTORS=1 cargo test -p unseal-proto --test vectors` in `desktop/` |
| all icons | `branding/make-icons.swift` | `swift branding/make-icons.swift` |
| symbols of the Android app | Material Icons | `mobile/scripts/make-android-symbols.swift` |
| `mobile/test/fixtures/swiftui_curves.json` | SwiftUI | `swift mobile/scripts/swiftui-curves.swift` |

## Licence

[GPL-3.0-only](LICENSE), required by Bitwarden's IPC library, which the desktop app uses. The window is made with
[Slint](https://slint.dev), also under the GPL.
