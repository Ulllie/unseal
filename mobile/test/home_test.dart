import 'package:flutter/widgets.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:unseal/app.dart';
import 'package:unseal/home/hero_view.dart';
import 'package:unseal/home/swipe_to_unlock.dart';
import 'package:unseal/strings.dart';
import 'package:unseal_native/unseal_native.dart';

import 'support/fakes.dart';

const _both = TargetPlatformVariant({TargetPlatform.iOS, TargetPlatform.android});

/// The screens are the same on both phones; only the font and the words about biometrics differ.
void testBoth(String name, WidgetTesterCallback body) => testWidgets(name, body, variant: _both);

void main() {
  late FakeHost host;
  late FakeUi ui;
  late UnsealClient client;

  Future<void> open(WidgetTester tester, Snapshot s) async {
    tester.view.physicalSize = const Size(402, 874) * 3;
    tester.view.devicePixelRatio = 3;
    addTearDown(tester.view.reset);
    host = FakeHost(s);
    ui = FakeUi();
    client = await UnsealClient.start(host: host, ui: ui);
    await tester.pumpWidget(UnsealApp(client: client));
    await tester.pump();
  }

  Future<void> show(WidgetTester tester, Snapshot s, {Duration wait = const Duration(seconds: 2)}) async {
    client.onSnapshot(s);
    await tester.pump();
    await tester.pump(wait);
    await tester.pump();
  }

  Offset knob(WidgetTester tester) => tester.getTopLeft(find.byType(SwipeToUnlock)) + const Offset(32, 32);

  testBoth('the whole swipe confirms the request on screen, once', (tester) async {
    await open(tester, snapshot(Phase.requested));
    await tester.dragFrom(knob(tester), const Offset(400, 0));
    await tester.pump();
    expect(host.calls, ['approve r1']);
    expect(ui.calls, ['begin', 'finish']);
  });

  testBoth('letting go near the end confirms, half way does not', (tester) async {
    await open(tester, snapshot(Phase.requested));
    const travel = 402 - 64 - 64.0;
    await tester.dragFrom(knob(tester), const Offset(travel * 0.5, 0));
    await tester.pump();
    await tester.pump(const Duration(seconds: 2));
    expect(host.calls, isEmpty);
    expect(ui.calls, ['begin', 'cancel']);
    await tester.dragFrom(knob(tester), const Offset(travel * 0.9, 0));
    expect(host.calls, ['approve r1']);
  });

  testBoth('only the knob can be dragged, a tap does nothing', (tester) async {
    await open(tester, snapshot(Phase.requested));
    await tester.dragFrom(knob(tester) + const Offset(120, 0), const Offset(400, 0));
    await tester.tapAt(knob(tester));
    expect(host.calls, isEmpty);
  });

  testBoth('a request that has just appeared cannot be confirmed', (tester) async {
    await open(tester, snapshot(Phase.requested, armed: false));
    await tester.dragFrom(knob(tester), const Offset(400, 0));
    expect(host.calls, isEmpty);
    await show(tester, snapshot(Phase.requested, armed: false, style: ConfirmStyle.button));
    await tester.tap(find.text(Strings.unlock));
    expect(host.calls, isEmpty);
    await show(tester, snapshot(Phase.requested, style: ConfirmStyle.button));
    await tester.tap(find.text(Strings.unlock));
    expect(host.calls, ['approve r1']);
  });

  testBoth('a swipe does not carry over to another request', (tester) async {
    await open(tester, snapshot(Phase.requested));
    final finger = await tester.startGesture(knob(tester));
    await finger.moveBy(const Offset(150, 0));
    await show(tester, snapshot(Phase.requested, request: 'r2'));
    await finger.moveBy(const Offset(250, 0));
    await finger.up();
    expect(host.calls, isNot(contains('approve r2')));
  });

  testBoth('every state shows its text and buttons', (tester) async {
    await open(tester, snapshot(Phase.idle));
    expect(find.text(Strings.ready), findsOneWidget);
    await show(tester, snapshot(Phase.requested, requests: 1, pending: 3));
    expect(find.text(Strings.ready), findsNothing);
    expect(find.text('user@example.com\nChrome на MacBook Pro\nЕщё запросов: 2'), findsOneWidget);
    await show(tester, snapshot(Phase.authenticating, requests: 1));
    expect(find.text('Подтвердите разблокировку на MacBook Pro'), findsOneWidget);
    expect(find.text(Strings.deny), findsNothing);
    await show(tester, snapshot(Phase.success, requests: 1, successes: 1));
    expect(find.text(Strings.unlocked), findsOneWidget);
    await show(tester, snapshot(Phase.failure, requests: 1, successes: 1, failures: 1));
    await tester.tap(find.text(Strings.retry));
    await tester.tap(find.text(Strings.cancel));
    expect(host.calls, ['retry', 'dismissFailure']);
    expect(ui.calls.where((c) => c.startsWith('feedback')), ['feedback light', 'feedback success', 'feedback error']);
  });

  testBoth('settings change the way to confirm', (tester) async {
    await open(tester, snapshot(Phase.idle));
    await tester.tap(find.bySemanticsLabel(Strings.settings));
    await tester.pump();
    await tester.pump(const Duration(seconds: 1));
    await tester.tap(find.text(Strings.button));
    expect(host.calls, ['style button']);
    await tester.tap(find.text(Strings.done));
    await tester.pump();
    await tester.pump(const Duration(seconds: 1));
    expect(find.text(Strings.confirmation), findsNothing);
  });

  testBoth('pairing: the scanner does not come back while the sheet leaves', (tester) async {
    PairInfo at(PairPhase p) => PairInfo(phase: p, error: p == PairPhase.failed ? 'Нет связи' : null, noteIsSerious: false);
    await open(tester, snapshot(Phase.idle, paired: false));
    await tester.tap(find.text(Strings.addMac));
    await tester.pump();
    await tester.pump(const Duration(seconds: 1));
    expect(find.byType(QrScanner), findsOneWidget);
    await show(tester, snapshot(Phase.idle, paired: false, pairing: at(PairPhase.failed)));
    expect(find.byType(QrScanner), findsNothing);
    await tester.tap(find.text(Strings.close));
    await tester.pump();
    expect(host.calls, ['cancelPairing']);
    await show(tester, snapshot(Phase.idle, paired: false), wait: const Duration(milliseconds: 20));
    for (var i = 0; i < 20; i++) {
      await tester.pump(const Duration(milliseconds: 50));
      expect(find.byType(QrScanner), findsNothing);
    }
    expect(find.text('Нет связи'), findsNothing);
    expect(host.calls, ['cancelPairing', 'cancelPairing']);
  });

  testBoth('pairing: codes are compared, then the sheet closes by itself', (tester) async {
    PairInfo at(PairPhase p) => PairInfo(phase: p, code: p == PairPhase.compareCodes ? '123 456' : null, noteIsSerious: false);
    await open(tester, snapshot(Phase.idle, paired: false));
    await tester.tap(find.text(Strings.addMac));
    await tester.pump();
    await tester.pump(const Duration(seconds: 1));
    await show(tester, snapshot(Phase.idle, paired: false, pairing: at(PairPhase.compareCodes)));
    expect(find.text('123 456'), findsOneWidget);
    await tester.tap(find.text(Strings.codesMatch));
    expect(host.calls, ['confirmCodes']);
    await show(tester, snapshot(Phase.idle, paired: false, pairing: at(PairPhase.waitingForMac)));
    await show(tester, snapshot(Phase.idle)..banner = 'Mac добавлен');
    expect(find.text(Strings.confirmOnMac), findsNothing);
    expect(find.text('Mac добавлен'), findsOneWidget);
    await tester.tap(find.text(Strings.ok));
    await tester.pump();
    expect(host.calls, contains('dismissBanner'));
  });

  testBoth('a Mac is removed only after the question', (tester) async {
    await open(tester, snapshot(Phase.idle));
    Future<void> tap(Finder f) async {
      await tester.tap(f);
      await tester.pump();
      await tester.pump(const Duration(seconds: 1));
    }

    await tap(find.bySemanticsLabel(Strings.myMacs));
    await tap(find.text('MacBook Pro').last);
    await tap(find.text(Strings.removePairing));
    expect(host.calls, isEmpty);
    await tap(find.text(Strings.remove));
    expect(host.calls, ['removeMac m1']);
  });

  testBoth('the picture makes room for the panel that asks for a finger, but not for Face ID', (tester) async {
    for (final finger in [true, false]) {
      await open(tester, snapshot(Phase.requested, finger: finger));
      final before = tester.getTopLeft(find.byType(HeroView)).dy;
      await show(tester, snapshot(Phase.authenticating, finger: finger));
      final moved = before - tester.getTopLeft(find.byType(HeroView)).dy;
      expect(moved, finger ? greaterThan(50) : 0);
      await tester.pumpWidget(const SizedBox());
    }
  });

  testBoth('settings speak about a finger', (tester) async {
    await open(tester, snapshot(Phase.idle, finger: true));
    await tester.tap(find.bySemanticsLabel(Strings.settings));
    await tester.pump();
    await tester.pump(const Duration(seconds: 1));
    expect(find.text(Strings.fingerFollows), findsOneWidget);
  });

  testWidgets('the back gesture goes one step at a time', (tester) async {
    await open(tester, snapshot(Phase.idle, finger: true));
    Future<void> settle() async {
      await tester.pump();
      await tester.pump(const Duration(seconds: 1));
    }

    await tester.tap(find.bySemanticsLabel(Strings.myMacs));
    await settle();
    await tester.tap(find.text('MacBook Pro').last);
    await settle();
    expect(find.text(Strings.removePairing), findsOneWidget);
    await tester.binding.handlePopRoute();
    await settle();
    expect(find.text(Strings.removePairing), findsNothing);
    expect(find.text(Strings.done), findsOneWidget);
    await tester.binding.handlePopRoute();
    await settle();
    expect(find.text(Strings.done), findsNothing);
    expect(find.text(Strings.ready), findsOneWidget);
  }, variant: TargetPlatformVariant.only(TargetPlatform.android));
}
