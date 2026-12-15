# Architecture

## Who does what

```
protocol/  unseal-proto      Noise, messages, QR code, key derivation. No input or output.

desktop/
  apps/unseal-agent          the app: wiring, menu, window (Slint, the same on every system)
  apps/unseal-nm-host        relay between browser and agent, knows nothing
  crates/unseal-core         THE DECISIONS: requests, limits, questions to the user, storage
  crates/unseal-crypto       format of the saved key file and its encryption
  crates/unseal-phone        the computer's side of the connection to a phone (not the phone app)
  crates/unseal-bw           Bitwarden's protocol; the only crate that uses its library
  crates/unseal-platform     what Unseal needs from an operating system, as traits; what the texts call things there
  crates/unseal-platform-macos   … and how macOS does it: Secure Enclave, Keychain, Touch ID, Bonjour
  crates/unseal-platform-windows … and how Windows does it: TPM, DPAPI, owner check with Windows Hello, mDNS
  crates/unseal-localipc     frames between nm-host and agent, and where the data folder is
  crates/unseal-manifests    tells browsers about Unseal, keeps a backup of what was there
  tools/                     a simulated phone and a simulated extension, for tests

mobile/
  lib/                       screens only: home/, sheets/, widgets/ (shared), motion/ (springs, keyframes)
  packages/unseal_native/    the plugin: the only door between the screens and the phone
    pigeons/messages.dart    the border itself
    ios/…/UnsealKit/         THE DECISIONS on an iPhone. Does not know Flutter
    ios/…/Sources/unseal_native/   scanner, haptics, the Flutter side of the plugin
    android/…/kit/           THE DECISIONS on Android. Does not know Flutter
    android/…/unseal_native/ Keystore, Wi-Fi, scanner, haptics, the Flutter side of the plugin
  rust/                      makes protocol/ callable from Swift and Kotlin
  ios/, android/             the shells that Xcode and Gradle need, next to no code
```

Dependencies point one way: apps → decisions → protocol. Anything that belongs to an operating system comes into the
logic through an interface (`unseal-platform` on the desktop, `UnlockKeyProvider` and its neighbours on the phones), so that
tests can replace it.

The crates `unseal-platform-*` have the same public names. `apps/unseal-agent/src/os.rs` picks one, and nothing else in
the agent asks which system it runs on, apart from the endpoint (`ipc.rs`), the log and a few lines for the window system.
**A new system** (Linux) needs: such a crate, its line in `os.rs`, its words in `unseal-platform/src/words.rs`, and its
browsers in `unseal-manifests`. The socket and the data folder for Linux are there already.

This guide says "Mac" where the first version ran only there. On Windows read: TPM for Secure Enclave, files encrypted
by DPAPI for the Keychain, Windows Hello or the password for the owner check. Two things are weaker there. Windows does
not separate programs of one user from each other, so any of them can read those files and use the key in the TPM; the
share of the phone still keeps the saved key closed. And a browser Unseal does not recognise by its signature is let
through, but named as such on the phone. Without a usable TPM the key is a software key; About says so.

## One unlock with the phone

1. The extension asks for an unlock. The browser runs `unseal-nm-host`, which passes everything on to the agent
   (`browser_socket.rs`). The agent accepts only its own `unseal-nm-host`, started by a properly signed browser.
2. `unseal-bw` understands the request and calls `Agent::unlock`, which calls `UnlockCoordinator::unlock`.
3. The coordinator admits one request at a time and hands it to an `Approver`: `PhoneApprover` or `BiometricApprover`.
4. `unseal-phone` opens a port and announces it on the local network, only while a request waits.
5. The phone recognises its Mac by a tag that changes every ten minutes (`RequestsMonitor`), connects
   (`DesktopSession`, `SecureChannel`) and shows the request (`AppController`).
6. The user confirms. The secure chip computes a secret after Face ID or the fingerprint; the protocol turns it into a
   *share*, valid for this one saved key, and the phone sends it.
7. The Mac combines the share with a secret of its own Secure Enclave, opens the key, gives it to the extension and
   encrypts it again under fresh keys, so that the share is worthless afterwards.
8. The Mac reports `result: ok`. Only then does the phone show success.

With Touch ID, steps 4 to 6 are the Touch ID prompt of the Mac.

## One pairing

1. The Mac shows a QR code: its public key, a one-time secret and its addresses. Valid for 120 seconds.
2. The phone scans it. The contents go from the camera straight to `PairingSession`, never to Dart.
3. Both show the same six digits, computed from the handshake. The user confirms on both sides.
4. The present way to unlock approves the change. If there is nothing to hand over, the owner of the Mac does, with
   Touch ID or the password.
5. The Mac sends the long-term secrets of this pair. The keys of connected accounts move to the new holder at once.

A key of an account is saved only after the user has agreed: the extension sends it by itself when it is unlocked, and
`UnlockCoordinator::offer_key` turns that into a question.

## Rules that the structure protects

- **Secrets never reach Dart.** Dart receives what to show and returns commands with the id of a request. Native code
  checks whether that request is still the one on the screen, and asks for biometrics itself.
- **A key never moves silently** to another phone or to other fingerprints.
- **No cryptography outside Rust** except what only the chip can do.
- **Weak switches for tests** (`--insecure-*`) exist only with the feature `insecure-dev`, and a release build with it
  does not compile. The software keys of the phone apps exist only in debug builds.

## Swift and Kotlin: the same parts

The two phone apps follow the same plan. If you change one, look at the other.

| Part | Swift (`UnsealKit`) | Kotlin (`app.unseal.kit`) |
|---|---|---|
| State of the app, one request at a time | `AppController` | `AppController` |
| Pairing | `PairingSession`, `Connector` | `PairingSession`, `Connector` |
| Session with one Mac | `DesktopSession` | `DesktopSession` |
| Finding Macs, all sessions | `RequestsMonitor`, `Discovery` | `RequestsMonitor`, `Discovery` |
| Encrypted channel, frames | `SecureChannel`, `FrameTransport` | `SecureChannel`, `FrameTransport` |
| Calls to the Rust protocol | `ProtoBackend` (interface), `UnsealFFIBackend` | `ProtoBackend` (direct) |
| Key in the chip | `UnlockKeys` | `UnlockKeys` (interface), `KeystoreUnlockKeys` in the plugin |
| Saved Macs | `Storage` | `Storage` (interface), `KeystoreVault` in the plugin |
| Network | `FrameTransport`, `Discovery` | `WifiNetwork` in the plugin |

On Android whatever needs the system lives in the plugin package, because the tests of the kit run without a phone. On
iOS the kit has it too: the same frameworks exist on the Mac where its tests run.

## Words

| Word | Meaning |
|---|---|
| desktop | The Mac, in the code and in the protocol |
| method, approver | The way to unlock: phone or Touch ID. Only one at a time |
| holder | Who can open a saved key now: one particular phone, or Touch ID with the present fingerprints |
| owner | The person the Mac belongs to (`OwnerCheck`: Touch ID or password). In the Keychain the record of the holder is called `owner` too; that is an old name that has to stay |
| slot | The key of an account, encrypted for one holder |
| vault, blob | The saved file of one account with its slot |
| offer | A key the extension has sent, waiting for the user's yes |
| SAS | The six digits to compare while pairing |
| share | What the phone returns for one unlock |
| `rid` | Id of a request |
| `P_static`, `D_static` | Keys of phone and desktop for the encrypted channel |
| `P_unlock` | The phone's key in its secure chip, used only after biometrics |
| `M_se`, `M_bio` | Keys in the Secure Enclave of the Mac; `M_bio` only after Touch ID |
| `psk_qr`, `psk_lt` | Shared secret from the QR code, and the long-term one of a pair |
| `k_disc` | Secret for the changing tag by which a phone recognises its Mac |

The animations of the phone app were first made in SwiftUI. Where a comment or a test mentions "the SwiftUI app" or
"the original", it means that earlier version, which is not in this repository.

## Names that must not change

They are on the devices of users or agreed with the other side. Renaming one loses data or breaks older versions.

- **Protocol:** everything in `protocol/testvectors.json`, the message names, `unseal://pair/v1`, `unseal/pair/v1`,
  `unseal/session/v1`, `_unseal._tcp`, the strings in key derivation (`unseal/v1/…`, `unseal/v2/…`).
- **Mac:** `com.unseal.desktop` (app, Keychain, login item); in the Keychain `owner`, `d_static`, `m_se_handle`,
  `m_bio`; the fields of `config.json` and of the vault files; `ipc.sock`, `ctl.sock`; the folder
  `~/Library/Application Support/Unseal`.
- **Windows:** the folder `%LOCALAPPDATA%\Unseal` with `keys` and `manifests`; the names of keys in the TPM
  (`unseal-…`); the pipes; `Unseal.Desktop` for notifications; the value `Unseal` in the Run key.
- **iPhone:** `app.unseal.phone.flutter` and its `.widget`; the Keychain service `app.unseal.pairing`; the property
  names of `PairingRecord`, which are its JSON keys.
- **Android:** `app.unseal.phone`; the folder `macs`, the aliases `records` and `unlock-…`, the preferences `unseal`,
  the names of `KeyLevel` and the record format in `Storage.kt`.
- **Bitwarden:** `com.8bit.bitwarden`, the name under which the extension looks for its desktop app.
