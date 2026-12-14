// The whole border between Dart and the native code. Regenerate with mobile/scripts/gen-channels.sh.
//
// No secrets cross it: Dart gets only what is shown on screen and sends back commands. Keys, the contents of the
// QR code and the network stay on the native side, which also checks whether a command is allowed.
import 'package:pigeon/pigeon.dart';

@ConfigurePigeon(PigeonOptions(
  dartOut: 'lib/src/messages.g.dart',
  swiftOut: 'ios/unseal_native/Sources/unseal_native/Messages.g.swift',
  kotlinOut: 'android/src/main/kotlin/app/unseal/unseal_native/Messages.g.kt',
  kotlinOptions: KotlinOptions(package: 'app.unseal.unseal_native'),
  dartPackageName: 'unseal_native',
))
enum Phase {
  idle,
  requested,

  /// System biometrics are running.
  authenticating,

  /// The share is on its way, waiting for the answer of the Mac.
  sending,

  /// Only after the Mac has confirmed.
  success,
  failure,
}

enum PairPhase { idle, connecting, compareCodes, waitingForMac, failed }

/// How a request is confirmed on the main screen. Biometrics follow either way.
enum ConfirmStyle { swipe, button }

enum SymbolWeight { regular, medium, semibold }

enum Haptic { success, error, light }

class RequestInfo {
  late String id;
  late String macId;
  late String account;
  late String browser;
  late String desktop;
  late int ttlMs;

  /// At the moment of the snapshot.
  late int remainingMs;
}

class MacInfo {
  late String id;
  late String name;
  late bool online;
  late String pairedShort;
  late String pairedLong;
  late String keyKind;
  late bool needsRepair;
}

class FailureInfo {
  late String title;
  late String message;
  late bool canRetry;
}

class PairInfo {
  late PairPhase phase;
  String? code;

  /// Set if this Mac is already in the list.
  String? note;
  late bool noteIsSerious;
  String? error;
}

class Snapshot {
  /// The app cannot work on this device.
  String? fatal;
  String? banner;
  late List<MacInfo> macs;
  late String status;
  late Phase phase;

  /// The request on screen; for a failure, the one that may be retried.
  RequestInfo? request;
  FailureInfo? failure;

  /// Confirming is enabled a moment after a new request appears.
  late bool armed;
  late int pendingCount;

  /// They only grow; a change starts an animation and haptics.
  late int successCount;
  late int failureCount;
  late int requestCount;
  late PairInfo pairing;
  late ConfirmStyle confirmStyle;
  late String biometryName;
  late String biometrySymbol;
}

class SymbolImage {
  late Uint8List png;
  late double width;
  late double height;
  late double scale;
}

@HostApi()
abstract class UnsealHostApi {
  /// Begins to send snapshots and to look for Macs. Returns the current state.
  Snapshot start();
  void approve(String requestId);
  void deny(String requestId);
  void retry();
  void dismissFailure();
  void dismissBanner();
  void confirmCodes();
  void cancelPairing();
  void removeMac(String macId);
  void setConfirmStyle(ConfirmStyle style);
}

@HostApi()
abstract class PlatformUiApi {
  /// A system symbol as a white image. Null if there is none by that name.
  SymbolImage? symbol(String name, double size, SymbolWeight weight);
  void feedback(Haptic kind);
  void swipePrepare();
  void swipeBegin();
  void swipeUpdate(double progress);
  void swipeCancel();
  void swipeFinish();
  void swipeStop();
}

@FlutterApi()
abstract class UnsealFlutterApi {
  void onSnapshot(Snapshot snapshot);
}
