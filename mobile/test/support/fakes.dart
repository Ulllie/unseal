import 'package:unseal_native/src/messages.g.dart';

Snapshot snapshot(
  Phase phase, {
  String request = 'r1',
  bool paired = true,
  bool online = true,
  bool armed = true,
  int requests = 0,
  int failures = 0,
  int successes = 0,
  int pending = 1,
  ConfirmStyle style = ConfirmStyle.swipe,
  PairInfo? pairing,
  String status = '',
  bool finger = false,
}) =>
    Snapshot(
      macs: [
        if (paired)
          MacInfo(
              id: 'm1',
              name: 'MacBook Pro',
              online: online,
              pairedShort: '14 дек. 2026 г., 12:00',
              pairedLong: '14 декабря 2026 г., 12:00',
              keyKind: 'Secure Enclave',
              needsRepair: false),
      ],
      status: status,
      phase: phase,
      request: phase == Phase.idle
          ? null
          : RequestInfo(
              id: request, macId: 'm1', account: 'user@example.com', browser: 'Chrome', desktop: 'MacBook Pro', ttlMs: 60000, remainingMs: 60000),
      failure: phase == Phase.failure ? FailureInfo(title: 'Не удалось разблокировать', message: 'Соединение закрыто.', canRetry: true) : null,
      armed: armed,
      pendingCount: pending,
      successCount: successes,
      failureCount: failures,
      requestCount: requests,
      pairing: pairing ?? PairInfo(phase: PairPhase.idle, noteIsSerious: false),
      confirmStyle: style,
      biometryName: finger ? 'Отпечаток пальца' : 'Touch ID',
      biometrySymbol: finger ? 'fingerprint' : 'touchid',
    );

/// Records the commands that the interface sends.
class FakeHost extends UnsealHostApi {
  FakeHost(this.first);

  final Snapshot first;
  final calls = <String>[];

  @override
  Future<Snapshot> start() async => first;
  @override
  Future<void> approve(String requestId) async => calls.add('approve $requestId');
  @override
  Future<void> deny(String requestId) async => calls.add('deny $requestId');
  @override
  Future<void> retry() async => calls.add('retry');
  @override
  Future<void> dismissFailure() async => calls.add('dismissFailure');
  @override
  Future<void> dismissBanner() async => calls.add('dismissBanner');
  @override
  Future<void> confirmCodes() async => calls.add('confirmCodes');
  @override
  Future<void> cancelPairing() async => calls.add('cancelPairing');
  @override
  Future<void> removeMac(String macId) async => calls.add('removeMac $macId');
  @override
  Future<void> setConfirmStyle(ConfirmStyle style) async => calls.add('style ${style.name}');
}

class FakeUi extends PlatformUiApi {
  final calls = <String>[];

  @override
  Future<SymbolImage?> symbol(String name, double size, SymbolWeight weight) async => null;
  @override
  Future<void> feedback(Haptic kind) async => calls.add('feedback ${kind.name}');
  @override
  Future<void> swipePrepare() async {}
  @override
  Future<void> swipeBegin() async => calls.add('begin');
  @override
  Future<void> swipeUpdate(double progress) async {}
  @override
  Future<void> swipeCancel() async => calls.add('cancel');
  @override
  Future<void> swipeFinish() async => calls.add('finish');
  @override
  Future<void> swipeStop() async {}
}
