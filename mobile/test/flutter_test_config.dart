import 'dart:async';
import 'dart:io';

import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';

/// Tests draw with the system font of the Mac for iOS and with Roboto for Android, so that sizes are the ones seen on the phone.
Future<void> testExecutable(FutureOr<void> Function() testMain) async {
  TestWidgetsFlutterBinding.ensureInitialized();
  final font = File('/System/Library/Fonts/SFNS.ttf');
  if (font.existsSync()) {
    final bytes = font.readAsBytesSync();
    for (final family in ['CupertinoSystemText', 'CupertinoSystemDisplay']) {
      await (FontLoader(family)..addFont(Future.value(ByteData.sublistView(bytes)))).load();
    }
  }
  final fonts = '${Platform.environment['FLUTTER_ROOT']}/bin/cache/artifacts/material_fonts';
  final roboto = FontLoader('Roboto');
  for (final weight in ['Regular', 'Medium', 'Bold']) {
    roboto.addFont(Future.value(ByteData.sublistView(File('$fonts/Roboto-$weight.ttf').readAsBytesSync())));
  }
  await roboto.load();
  await testMain();
}
