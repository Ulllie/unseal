// Pictures of every state, to be laid next to pictures of the SwiftUI app. Not a test of its own:
// SHOTS_OUT=… SHOTS_SYMBOLS=… flutter test test/reference_shots.dart --update-goldens
// With SHOTS_ANDROID=1 the screens are the ones of Android.
import 'dart:convert';
import 'dart:io';

import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:unseal/app.dart';
import 'package:unseal/home/home_screen.dart';
import 'package:unseal/home/swipe_to_unlock.dart';
import 'package:unseal/sheets/sheet_widgets.dart';
import 'package:unseal/strings.dart';
import 'package:unseal_native/unseal_native.dart';

import 'support/fakes.dart' hide snapshot;
import 'support/fakes.dart' as fakes show snapshot;

/// Symbols drawn beforehand into SHOTS_SYMBOLS as "name size weight.png" with sizes in symbols.json.
class _DrawnUi extends FakeUi {
  _DrawnUi(this.dir);

  final String dir;
  late final sizes = jsonDecode(File('$dir/symbols.json').readAsStringSync()) as Map<String, dynamic>;

  @override
  Future<SymbolImage?> symbol(String name, double size, SymbolWeight weight) async {
    final key = '$name ${size.toInt()} ${weight.name}';
    final s = sizes[key] as List?;
    if (s == null) return null;
    return SymbolImage(
        png: File('$dir/$key.png').readAsBytesSync(), width: (s[0] as num).toDouble(), height: (s[1] as num).toDouble(), scale: 3);
  }
}

void main() {
  final out = Platform.environment['SHOTS_OUT'], symbols = Platform.environment['SHOTS_SYMBOLS'];
  if (out == null || symbols == null) return;
  final android = Platform.environment['SHOTS_ANDROID'] != null;
  final variant = TargetPlatformVariant.only(android ? TargetPlatform.android : TargetPlatform.iOS);
  Snapshot snapshot(Phase phase, {bool online = true, PairInfo? pairing}) => fakes.snapshot(phase, online: online, pairing: pairing, finger: android);

  Future<UnsealClient> open(WidgetTester tester, Snapshot s) async {
    tester.view.physicalSize = const Size(402, 778) * 3;
    tester.view.devicePixelRatio = 3;
    addTearDown(tester.view.reset);
    final client = await UnsealClient.start(host: FakeHost(s), ui: _DrawnUi(symbols));
    await tester.runAsync(() => Symbols.load(client.ui, [...homeSymbols(android ? 'fingerprint' : 'touchid'), ...sheetSymbols]));
    await tester.pumpWidget(UnsealApp(client: client));
    await tester.pump();
    return client;
  }

  Future<void> shot(String name) => expectLater(find.byType(UnsealApp), matchesGoldenFile('$out/$name.png'));

  for (final phase in Phase.values) {
    testWidgets(phase.name, (tester) async {
      await open(tester, snapshot(phase, online: phase != Phase.idle));
      await shot(phase.name);
    }, variant: variant);
  }

  testWidgets('swipe', (tester) async {
    await open(tester, snapshot(Phase.requested));
    final finger = await tester.startGesture(tester.getTopLeft(find.byType(SwipeToUnlock)) + const Offset(32, 32));
    for (final p in [30, 70]) {
      await finger.moveTo(tester.getTopLeft(find.byType(SwipeToUnlock)) + Offset(32 + 2.74 * p, 32));
      await tester.pump();
      await shot('swipe$p');
    }
  }, variant: variant);

  testWidgets('sheets', (tester) async {
    // The camera is a native view; here it stays empty.
    tester.binding.defaultBinaryMessenger.setMockMethodCallHandler(SystemChannels.platform_views, (_) async => null);
    final client = await open(tester, snapshot(Phase.idle));
    Future<void> settle() async {
      await tester.pump();
      await tester.pump(const Duration(seconds: 1));
    }

    await tester.tap(find.bySemanticsLabel(Strings.settings));
    await settle();
    await shot('settings');
    await tester.tap(find.text(Strings.done));
    await settle();
    await tester.tap(find.bySemanticsLabel(Strings.myMacs));
    await settle();
    await shot('macs');
    await tester.tap(find.text('MacBook Pro').last);
    await settle();
    await shot('mac');
    await tester.tap(find.bySemanticsLabel(Strings.myMacs).last);
    await settle();
    await tester.tap(find.bySemanticsLabel(Strings.addMac));
    await settle();
    client.onSnapshot(snapshot(Phase.idle,
        pairing: PairInfo(
            phase: PairPhase.compareCodes,
            code: '123 456',
            note: '«MacBook Pro» уже добавлен. Прежнее сопряжение будет заменено новым.',
            noteIsSerious: false)));
    await settle();
    await shot('codes');
  }, variant: variant);
}
