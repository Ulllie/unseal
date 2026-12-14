import 'dart:async';

import 'package:flutter/foundation.dart';

import 'messages.g.dart';

/// Time left to answer a request, counted on this device from the moment the snapshot arrived.
class Countdown {
  Countdown(RequestInfo r, this._clock)
      : _ttlMs = r.ttlMs,
        _endMs = _clock.elapsedMilliseconds + r.remainingMs;

  final int _ttlMs, _endMs;
  final Stopwatch _clock;

  /// 1 when the request has just come, 0 when it has expired.
  double get fraction => _ttlMs <= 0 ? 0 : ((_endMs - _clock.elapsedMilliseconds) / _ttlMs).clamp(0, 1);
}

extension Biometry on Snapshot {
  /// A finger, not a face: the texts and the picture differ.
  bool get byFinger => biometrySymbol == 'fingerprint';
}

/// Holds the last snapshot of the native state and passes commands on.
class UnsealClient extends ChangeNotifier implements UnsealFlutterApi {
  UnsealClient._(this._host, this.ui, this._snapshot) {
    _count();
  }

  /// [host] and [ui] are replaced in tests.
  static Future<UnsealClient> start({UnsealHostApi? host, PlatformUiApi? ui}) async {
    host ??= UnsealHostApi();
    final client = UnsealClient._(host, ui ?? PlatformUiApi(), await host.start());
    UnsealFlutterApi.setUp(client);
    return client;
  }

  final UnsealHostApi _host;
  final PlatformUiApi ui;
  final Stopwatch _clock = Stopwatch()..start();

  Snapshot _snapshot;
  Snapshot get snapshot => _snapshot;

  Countdown? _countdown;
  Countdown? get countdown => _countdown;

  void _count() {
    final r = _snapshot.request;
    _countdown = r == null ? null : Countdown(r, _clock);
  }

  @override
  void onSnapshot(Snapshot snapshot) {
    _snapshot = snapshot;
    _count();
    notifyListeners();
  }

  // The answer to every command is the next snapshot. A command that is not allowed any more is ignored natively.
  void approve(String requestId) => unawaited(_host.approve(requestId));
  void deny(String requestId) => unawaited(_host.deny(requestId));
  void retry() => unawaited(_host.retry());
  void dismissFailure() => unawaited(_host.dismissFailure());
  void dismissBanner() => unawaited(_host.dismissBanner());
  void confirmCodes() => unawaited(_host.confirmCodes());
  void cancelPairing() => unawaited(_host.cancelPairing());
  void removeMac(String macId) => unawaited(_host.removeMac(macId));
  void setConfirmStyle(ConfirmStyle style) => unawaited(_host.setConfirmStyle(style));
}
